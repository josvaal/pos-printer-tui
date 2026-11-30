use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::windows::printers::PrinterInfo;
use crate::windows::system::SystemStatus;
use crate::windows::usb::{PortInfo, UsbDeviceInfo};
use crate::windows::{escpos, installer, printers, system, usb};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Printers,
    UsbPorts,
    SystemLog,
    Setup,
}

impl Tab {
    pub fn next(self) -> Self {
        match self {
            Tab::Printers => Tab::UsbPorts,
            Tab::UsbPorts => Tab::SystemLog,
            Tab::SystemLog => Tab::Setup,
            Tab::Setup => Tab::Printers,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Snapshot {
    pub printers: Vec<PrinterInfo>,
    pub ports: Vec<PortInfo>,
    pub usb_devices: Vec<UsbDeviceInfo>,
    pub system: SystemStatus,
}

pub enum WorkerCmd {
    RefreshAll,
    AutoFix(String),
    SetOffline(String, bool),
    SetBidi(String, bool),
    SetPort(String, String),
    ClearQueue(String),
    PrintTest(String, String),
    RemovePort(String),
    ApplyUsbFixes,
    RestartSpooler,
    LaunchInstaller,
}

pub enum WorkerEvent {
    Refreshed(Result<Snapshot, String>),
    ActionResult(Result<Vec<String>, String>),
}

pub struct App {
    pub tab: Tab,
    pub printers: Vec<PrinterInfo>,
    pub ports: Vec<PortInfo>,
    pub usb_devices: Vec<UsbDeviceInfo>,
    pub system: SystemStatus,
    pub selected_printer: usize,
    pub selected_port: usize,
    pub setup_step: usize,
    pub setup_done: [bool; 4],
    pub port_modal_open: bool,
    pub modal_port_idx: usize,
    pub busy: bool,
    pub status_msg: String,
    pub logs: Vec<String>,
    pub should_quit: bool,
    tx: Sender<WorkerCmd>,
    rx: Receiver<WorkerEvent>,
}

impl App {
    pub fn new() -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel::<WorkerCmd>();
        let (evt_tx, evt_rx) = mpsc::channel::<WorkerEvent>();

        thread::spawn(move || worker_loop(cmd_rx, evt_tx));

        let app = Self {
            tab: Tab::Printers,
            printers: Vec::new(),
            ports: Vec::new(),
            usb_devices: Vec::new(),
            system: SystemStatus {
                is_admin: system::is_elevated(),
                ..Default::default()
            },
            selected_printer: 0,
            selected_port: 0,
            setup_step: 0,
            setup_done: [false; 4],
            port_modal_open: false,
            modal_port_idx: 0,
            busy: true,
            status_msg: "Cargando impresoras y puertos USB...".to_string(),
            logs: vec!["Iniciado POS Printer TUI.".to_string()],
            should_quit: false,
            tx: cmd_tx,
            rx: evt_rx,
        };
        let _ = app.tx.send(WorkerCmd::RefreshAll);
        app
    }

    pub fn poll_worker(&mut self) {
        while let Ok(evt) = self.rx.try_recv() {
            self.busy = false;
            match evt {
                WorkerEvent::Refreshed(Ok(snap)) => {
                    self.printers = snap.printers;
                    self.ports = snap.ports;
                    self.usb_devices = snap.usb_devices;
                    self.system = snap.system;
                    if self.selected_printer >= self.printers.len() && !self.printers.is_empty() {
                        self.selected_printer = self.printers.len() - 1;
                    }
                    if self.selected_port >= self.ports.len() && !self.ports.is_empty() {
                        self.selected_port = self.ports.len() - 1;
                    }
                    self.status_msg = format!(
                        "Actualizado: {} impresora(s), {} puerto(s).",
                        self.printers.len(),
                        self.ports.len()
                    );
                }
                WorkerEvent::Refreshed(Err(e)) => {
                    self.status_msg = format!("Error al actualizar: {}", e);
                    self.push_log(&self.status_msg.clone());
                }
                WorkerEvent::ActionResult(Ok(msgs)) => {
                    if let Some(last) = msgs.last() {
                        self.status_msg = last.clone();
                    }
                    for m in msgs {
                        self.push_log(&m);
                    }
                    self.busy = true;
                    let _ = self.tx.send(WorkerCmd::RefreshAll);
                }
                WorkerEvent::ActionResult(Err(e)) => {
                    self.status_msg = format!("Error: {}", e);
                    self.push_log(&self.status_msg.clone());
                }
            }
        }
    }

    pub fn push_log(&mut self, msg: &str) {
        self.logs.push(msg.to_string());
        if self.logs.len() > 200 {
            self.logs.remove(0);
        }
    }

    pub fn current_printer(&self) -> Option<&PrinterInfo> {
        self.printers.get(self.selected_printer)
    }

    pub fn is_port_in_use(&self, port_name: &str) -> bool {
        self.printers.iter().any(|p| p.port_name.eq_ignore_ascii_case(port_name))
    }

    pub fn handle_key(&mut self, key: KeyEvent) {
        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            self.should_quit = true;
            return;
        }

        if self.port_modal_open {
            self.handle_modal_key(key);
            return;
        }

        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => self.should_quit = true,
            KeyCode::Tab => self.tab = self.tab.next(),
            KeyCode::Char('1') => self.tab = Tab::Printers,
            KeyCode::Char('2') => self.tab = Tab::UsbPorts,
            KeyCode::Char('3') => self.tab = Tab::SystemLog,
            KeyCode::Char('4') => self.tab = Tab::Setup,
            KeyCode::Char('r') => self.send_cmd(WorkerCmd::RefreshAll, "Actualizando estado..."),
            KeyCode::Char('a') => {
                if !self.system.is_admin {
                    match system::relaunch_as_admin() {
                        Ok(_) => self.should_quit = true,
                        Err(e) => {
                            self.status_msg = e.clone();
                            self.push_log(&e);
                        }
                    }
                }
            }
            KeyCode::Up | KeyCode::Char('k') => self.move_selection(-1),
            KeyCode::Down | KeyCode::Char('j') => self.move_selection(1),
            _ => self.handle_tab_key(key),
        }
    }

    fn handle_modal_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => self.port_modal_open = false,
            KeyCode::Up | KeyCode::Char('k') => {
                if self.modal_port_idx > 0 {
                    self.modal_port_idx -= 1;
                }
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if self.modal_port_idx + 1 < self.ports.len() {
                    self.modal_port_idx += 1;
                }
            }
            KeyCode::Enter => {
                if let (Some(printer), Some(port)) =
                    (self.current_printer().cloned(), self.ports.get(self.modal_port_idx).cloned())
                {
                    self.port_modal_open = false;
                    self.send_cmd(
                        WorkerCmd::SetPort(printer.name.clone(), port.name.clone()),
                        &format!("Cambiando puerto de '{}' a {}...", printer.name, port.name),
                    );
                }
            }
            _ => {}
        }
    }

    fn handle_tab_key(&mut self, key: KeyEvent) {
        match self.tab {
            Tab::Printers => {
                let Some(p) = self.current_printer().cloned() else {
                    return;
                };
                match key.code {
                    KeyCode::Char('f') => {
                        self.send_cmd(
                            WorkerCmd::AutoFix(p.name.clone()),
                            &format!("Aplicando Auto-Fix a '{}'...", p.name),
                        );
                    }
                    KeyCode::Char('o') => {
                        self.send_cmd(
                            WorkerCmd::SetOffline(p.name.clone(), false),
                            &format!("Quitando modo Sin conexión en '{}'...", p.name),
                        );
                    }
                    KeyCode::Char('b') => {
                        self.send_cmd(
                            WorkerCmd::SetBidi(p.name.clone(), false),
                            &format!("Desactivando bidireccional en '{}'...", p.name),
                        );
                    }
                    KeyCode::Char('c') => {
                        self.send_cmd(
                            WorkerCmd::ClearQueue(p.name.clone()),
                            &format!("Limpiando cola de '{}'...", p.name),
                        );
                    }
                    KeyCode::Char('t') => {
                        self.send_cmd(
                            WorkerCmd::PrintTest(p.name.clone(), p.port_name.clone()),
                            &format!("Enviando ticket de prueba a '{}'...", p.name),
                        );
                    }
                    KeyCode::Char('p') => {
                        if !self.ports.is_empty() {
                            self.modal_port_idx = self
                                .ports
                                .iter()
                                .position(|pt| pt.name.eq_ignore_ascii_case(&p.port_name))
                                .unwrap_or(0);
                            self.port_modal_open = true;
                        }
                    }
                    _ => {}
                }
            }
            Tab::UsbPorts => match key.code {
                KeyCode::Char('u') => {
                    self.send_cmd(
                        WorkerCmd::ApplyUsbFixes,
                        "Aplicando optimizaciones de energía USB...",
                    );
                }
                KeyCode::Char('d') => {
                    if let Some(port) = self.ports.get(self.selected_port).cloned() {
                        if self.is_port_in_use(&port.name) {
                            self.status_msg = format!(
                                "No se puede eliminar '{}': está asignado a una impresora.",
                                port.name
                            );
                        } else {
                            self.send_cmd(
                                WorkerCmd::RemovePort(port.name.clone()),
                                &format!("Eliminando puerto huérfano '{}'...", port.name),
                            );
                        }
                    }
                }
                _ => {}
            },
            Tab::SystemLog => match key.code {
                KeyCode::Char('s') => {
                    self.send_cmd(WorkerCmd::RestartSpooler, "Reiniciando servicio Spooler...");
                }
                KeyCode::Char('u') => {
                    self.send_cmd(
                        WorkerCmd::ApplyUsbFixes,
                        "Aplicando optimizaciones de energía USB...",
                    );
                }
                _ => {}
            },
            Tab::Setup => {
                if key.code == KeyCode::Enter {
                    self.execute_setup_step();
                }
            }
        }
    }

    fn execute_setup_step(&mut self) {
        match self.setup_step {
            0 => {
                self.setup_done[0] = true;
                self.send_cmd(
                    WorkerCmd::LaunchInstaller,
                    "Abriendo instalador universal de drivers (80mm / 50mm)...",
                );
            }
            1 => {
                self.setup_done[1] = true;
                self.send_cmd(
                    WorkerCmd::ApplyUsbFixes,
                    "Optimizando energía USB...",
                );
            }
            2 => {
                if let Some(p) = self.current_printer().cloned() {
                    self.setup_done[2] = true;
                    self.send_cmd(
                        WorkerCmd::AutoFix(p.name.clone()),
                        &format!("Aplicando Auto-Fix a '{}'...", p.name),
                    );
                } else {
                    self.status_msg = "No hay ninguna impresora detectada para Auto-Fix.".to_string();
                }
            }
            3 => {
                if let Some(p) = self.current_printer().cloned() {
                    self.setup_done[3] = true;
                    self.send_cmd(
                        WorkerCmd::PrintTest(p.name.clone(), p.port_name.clone()),
                        &format!("Enviando ticket de prueba a '{}'...", p.name),
                    );
                } else {
                    self.status_msg = "No hay ninguna impresora detectada para probar.".to_string();
                }
            }
            _ => {}
        }
    }

    fn move_selection(&mut self, delta: isize) {
        match self.tab {
            Tab::Printers if !self.printers.is_empty() => {
                let len = self.printers.len() as isize;
                self.selected_printer = (self.selected_printer as isize + delta).clamp(0, len - 1) as usize;
            }
            Tab::UsbPorts if !self.ports.is_empty() => {
                let len = self.ports.len() as isize;
                self.selected_port = (self.selected_port as isize + delta).clamp(0, len - 1) as usize;
            }
            Tab::Setup => {
                self.setup_step = (self.setup_step as isize + delta).clamp(0, 3) as usize;
            }
            _ => {}
        }
    }

    fn send_cmd(&mut self, cmd: WorkerCmd, msg: &str) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.status_msg = msg.to_string();
        let _ = self.tx.send(cmd);
    }
}

fn worker_loop(rx: Receiver<WorkerCmd>, tx: Sender<WorkerEvent>) {
    while let Ok(cmd) = rx.recv() {
        match cmd {
            WorkerCmd::RefreshAll => {
                let res = (|| {
                    let printers = printers::list_printers()?;
                    let ports = usb::list_ports()?;
                    let usb_devices = usb::list_usb_printer_devices()?;
                    let system = system::get_system_status();
                    Ok(Snapshot {
                        printers,
                        ports,
                        usb_devices,
                        system,
                    })
                })();
                let _ = tx.send(WorkerEvent::Refreshed(res));
            }
            WorkerCmd::AutoFix(name) => {
                let _ = tx.send(WorkerEvent::ActionResult(printers::auto_fix_printer(&name)));
            }
            WorkerCmd::SetOffline(name, offline) => {
                let res = printers::set_work_offline(&name, offline).map(|m| vec![m]);
                let _ = tx.send(WorkerEvent::ActionResult(res));
            }
            WorkerCmd::SetBidi(name, enable) => {
                let res = printers::set_bidi(&name, enable).map(|m| vec![m]);
                let _ = tx.send(WorkerEvent::ActionResult(res));
            }
            WorkerCmd::SetPort(name, port) => {
                let res = printers::set_printer_port(&name, &port).map(|m| vec![m]);
                let _ = tx.send(WorkerEvent::ActionResult(res));
            }
            WorkerCmd::ClearQueue(name) => {
                let res = printers::clear_print_queue(&name).map(|m| vec![m]);
                let _ = tx.send(WorkerEvent::ActionResult(res));
            }
            WorkerCmd::PrintTest(name, port) => {
                let res = escpos::print_test_ticket(&name, &port).map(|m| vec![m]);
                let _ = tx.send(WorkerEvent::ActionResult(res));
            }
            WorkerCmd::RemovePort(port) => {
                let res = usb::remove_port(&port).map(|m| vec![m]);
                let _ = tx.send(WorkerEvent::ActionResult(res));
            }
            WorkerCmd::ApplyUsbFixes => {
                let _ = tx.send(WorkerEvent::ActionResult(usb::apply_usb_power_fixes()));
            }
            WorkerCmd::RestartSpooler => {
                let res = system::restart_spooler().map(|m| vec![m]);
                let _ = tx.send(WorkerEvent::ActionResult(res));
            }
            WorkerCmd::LaunchInstaller => {
                let res = installer::launch_driver_installer().map(|m| vec![m]);
                let _ = tx.send(WorkerEvent::ActionResult(res));
            }
        }
    }
}
