use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::windows::network::DiscoveredPrinter;
use crate::windows::printers::PrinterInfo;
use crate::windows::system::SystemStatus;
use crate::windows::usb::{PortInfo, UsbDeviceInfo};
use crate::windows::{escpos, installer, network, printers, system, usb};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Printers,
    UsbPorts,
    SystemLog,
    Setup,
    Network,
}

impl Tab {
    pub fn next(self) -> Self {
        match self {
            Tab::Printers => Tab::UsbPorts,
            Tab::UsbPorts => Tab::SystemLog,
            Tab::SystemLog => Tab::Setup,
            Tab::Setup => Tab::Network,
            Tab::Network => Tab::Printers,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActiveModal {
    None,
    SelectPort,
    ManualIpInput {
        ip_input: String,
        port_input: String,
        editing_port: bool,
    },
    CreateNetPrinter {
        ip: String,
        port: u16,
        name_input: String,
        driver_idx: usize,
        focus_driver: bool,
    },
}

#[derive(Debug, Clone)]
pub struct Snapshot {
    pub printers: Vec<PrinterInfo>,
    pub ports: Vec<PortInfo>,
    pub usb_devices: Vec<UsbDeviceInfo>,
    pub installed_drivers: Vec<String>,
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
    ScanLan,
    TestNetTicket(String, u16),
    OpenWebUi(String),
    MigratePrinterToIp(String, String, u16),
    CreateNetPrinter(String, String, String, u16),
    SwitchToUsb(String),
}

pub enum WorkerEvent {
    Refreshed(Result<Snapshot, String>),
    LanScanned(Result<(Vec<String>, Vec<DiscoveredPrinter>), String>),
    ActionResult(Result<Vec<String>, String>),
}

pub struct App {
    pub tab: Tab,
    pub printers: Vec<PrinterInfo>,
    pub ports: Vec<PortInfo>,
    pub usb_devices: Vec<UsbDeviceInfo>,
    pub installed_drivers: Vec<String>,
    pub local_subnets: Vec<String>,
    pub discovered_net: Vec<DiscoveredPrinter>,
    pub system: SystemStatus,
    pub selected_printer: usize,
    pub selected_port: usize,
    pub selected_net: usize,
    pub setup_step: usize,
    pub setup_done: [bool; 4],
    pub modal: ActiveModal,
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
            installed_drivers: Vec::new(),
            local_subnets: Vec::new(),
            discovered_net: Vec::new(),
            system: SystemStatus {
                is_admin: system::is_elevated(),
                ..Default::default()
            },
            selected_printer: 0,
            selected_port: 0,
            selected_net: 0,
            setup_step: 0,
            setup_done: [false; 4],
            modal: ActiveModal::None,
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
                    self.installed_drivers = snap.installed_drivers;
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
                WorkerEvent::LanScanned(Ok((subnets, found))) => {
                    self.local_subnets = subnets;
                    let manual_items: Vec<DiscoveredPrinter> = self
                        .discovered_net
                        .iter()
                        .filter(|d| d.manual && !found.iter().any(|f| f.ip == d.ip && f.port == d.port))
                        .cloned()
                        .collect();
                    self.discovered_net = found;
                    self.discovered_net.extend(manual_items);
                    if self.selected_net >= self.discovered_net.len() && !self.discovered_net.is_empty() {
                        self.selected_net = self.discovered_net.len() - 1;
                    }
                    self.status_msg = format!(
                        "Escaneo LAN completo: {} ticketera(s) en puerto 9100.",
                        self.discovered_net.len()
                    );
                    self.push_log(&self.status_msg.clone());
                }
                WorkerEvent::LanScanned(Err(e)) => {
                    self.status_msg = format!("Error en escaneo LAN: {}", e);
                    self.push_log(&self.status_msg.clone());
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

        if self.modal != ActiveModal::None {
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
            KeyCode::Char('5') => self.tab = Tab::Network,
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
        match &mut self.modal {
            ActiveModal::None => {}
            ActiveModal::SelectPort => match key.code {
                KeyCode::Esc | KeyCode::Char('q') => self.modal = ActiveModal::None,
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
                        self.modal = ActiveModal::None;
                        self.send_cmd(
                            WorkerCmd::SetPort(printer.name.clone(), port.name.clone()),
                            &format!("Cambiando puerto de '{}' a {}...", printer.name, port.name),
                        );
                    }
                }
                _ => {}
            },
            ActiveModal::ManualIpInput {
                ip_input,
                port_input,
                editing_port,
            } => match key.code {
                KeyCode::Esc => self.modal = ActiveModal::None,
                KeyCode::Tab => *editing_port = !*editing_port,
                KeyCode::Backspace => {
                    if *editing_port {
                        port_input.pop();
                    } else {
                        ip_input.pop();
                    }
                }
                KeyCode::Char(c) if c.is_ascii_digit() || (!*editing_port && c == '.') => {
                    if *editing_port {
                        if port_input.len() < 5 {
                            port_input.push(c);
                        }
                    } else if ip_input.len() < 15 {
                        ip_input.push(c);
                    }
                }
                KeyCode::Enter => {
                    let ip_val = ip_input.trim().to_string();
                    let port_val = port_input.trim().parse::<u16>().unwrap_or(9100);
                    match network::parse_ipv4(&ip_val) {
                        Ok(_) => {
                            if let Some(pos) = self
                                .discovered_net
                                .iter()
                                .position(|d| d.ip == ip_val && d.port == port_val)
                            {
                                self.selected_net = pos;
                            } else {
                                self.discovered_net.push(DiscoveredPrinter {
                                    ip: ip_val.clone(),
                                    port: port_val,
                                    latency_ms: 0,
                                    has_web_ui: true,
                                    manual: true,
                                });
                                self.selected_net = self.discovered_net.len() - 1;
                            }
                            self.modal = ActiveModal::None;
                            self.status_msg = format!("IP fija agregada: {}:{}", ip_val, port_val);
                        }
                        Err(e) => {
                            self.status_msg = e;
                        }
                    }
                }
                _ => {}
            },
            ActiveModal::CreateNetPrinter {
                ip,
                port,
                name_input,
                driver_idx,
                focus_driver,
            } => match key.code {
                KeyCode::Esc => self.modal = ActiveModal::None,
                KeyCode::Tab => *focus_driver = !*focus_driver,
                KeyCode::Up if *focus_driver => {
                    if *driver_idx > 0 {
                        *driver_idx -= 1;
                    }
                }
                KeyCode::Down if *focus_driver => {
                    if *driver_idx + 1 < self.installed_drivers.len() {
                        *driver_idx += 1;
                    }
                }
                KeyCode::Backspace if !*focus_driver => {
                    name_input.pop();
                }
                KeyCode::Char(c) if !*focus_driver => {
                    if name_input.len() < 40 {
                        name_input.push(c);
                    }
                }
                KeyCode::Enter => {
                    let name = name_input.trim().to_string();
                    let ip_c = ip.clone();
                    let port_c = *port;
                    if let Some(driver) = self.installed_drivers.get(*driver_idx).cloned() {
                        self.modal = ActiveModal::None;
                        self.send_cmd(
                            WorkerCmd::CreateNetPrinter(name.clone(), driver, ip_c.clone(), port_c),
                            &format!("Creando impresora '{}' en {}:{}...", name, ip_c, port_c),
                        );
                    } else {
                        self.status_msg = "No hay drivers instalados para crear la impresora.".to_string();
                    }
                }
                _ => {}
            },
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
                            self.modal = ActiveModal::SelectPort;
                        }
                    }
                    KeyCode::Char('u') => {
                        self.send_cmd(
                            WorkerCmd::SwitchToUsb(p.name.clone()),
                            &format!("Regresando '{}' a puerto USB activo...", p.name),
                        );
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
            Tab::Network => match key.code {
                KeyCode::Char('e') => {
                    self.send_cmd(WorkerCmd::ScanLan, "Escaneando red LAN en puerto 9100...");
                }
                KeyCode::Char('i') => {
                    self.modal = ActiveModal::ManualIpInput {
                        ip_input: "192.168.1.".to_string(),
                        port_input: "9100".to_string(),
                        editing_port: false,
                    };
                }
                KeyCode::Char('t') => {
                    if let Some(d) = self.discovered_net.get(self.selected_net).cloned() {
                        self.send_cmd(
                            WorkerCmd::TestNetTicket(d.ip.clone(), d.port),
                            &format!("Enviando ticket RAW TCP a {}:{}...", d.ip, d.port),
                        );
                    }
                }
                KeyCode::Char('w') => {
                    if let Some(d) = self.discovered_net.get(self.selected_net).cloned() {
                        self.send_cmd(
                            WorkerCmd::OpenWebUi(d.ip.clone()),
                            &format!("Abriendo Web UI http://{}...", d.ip),
                        );
                    }
                }
                KeyCode::Char('m') => {
                    if let (Some(d), Some(p)) = (
                        self.discovered_net.get(self.selected_net).cloned(),
                        self.current_printer().cloned(),
                    ) {
                        self.send_cmd(
                            WorkerCmd::MigratePrinterToIp(p.name.clone(), d.ip.clone(), d.port),
                            &format!("Migrando '{}' a IP {}...", p.name, d.ip),
                        );
                    } else {
                        self.status_msg = "Selecciona una IP y asegúrate de tener una impresora.".to_string();
                    }
                }
                KeyCode::Char('n') => {
                    if let Some(d) = self.discovered_net.get(self.selected_net).cloned() {
                        let default_idx = self
                            .installed_drivers
                            .iter()
                            .position(|drv| drv.to_uppercase().contains("POS"))
                            .unwrap_or(0);
                        self.modal = ActiveModal::CreateNetPrinter {
                            ip: d.ip.clone(),
                            port: d.port,
                            name_input: format!("POS-80-RED-{}", d.ip.split('.').next_back().unwrap_or("1")),
                            driver_idx: default_idx,
                            focus_driver: false,
                        };
                    }
                }
                _ => {}
            },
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
            Tab::Network if !self.discovered_net.is_empty() => {
                let len = self.discovered_net.len() as isize;
                self.selected_net = (self.selected_net as isize + delta).clamp(0, len - 1) as usize;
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
                    let installed_drivers = network::list_installed_drivers().unwrap_or_default();
                    let system = system::get_system_status();
                    Ok(Snapshot {
                        printers,
                        ports,
                        usb_devices,
                        installed_drivers,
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
            WorkerCmd::ScanLan => {
                let _ = tx.send(WorkerEvent::LanScanned(network::scan_lan_printers(9100)));
            }
            WorkerCmd::TestNetTicket(ip, port) => {
                let res = network::test_and_print_tcp_ticket(&ip, port).map(|m| vec![m]);
                let _ = tx.send(WorkerEvent::ActionResult(res));
            }
            WorkerCmd::OpenWebUi(ip) => {
                let res = network::open_printer_web_ui(&ip).map(|m| vec![m]);
                let _ = tx.send(WorkerEvent::ActionResult(res));
            }
            WorkerCmd::MigratePrinterToIp(printer, ip, port) => {
                let _ = tx.send(WorkerEvent::ActionResult(network::migrate_printer_to_ip(
                    &printer, &ip, port,
                )));
            }
            WorkerCmd::CreateNetPrinter(name, driver, ip, port) => {
                let _ = tx.send(WorkerEvent::ActionResult(network::create_network_printer(
                    &name, &driver, &ip, port,
                )));
            }
            WorkerCmd::SwitchToUsb(name) => {
                let _ = tx.send(WorkerEvent::ActionResult(printers::switch_to_active_usb(&name)));
            }
        }
    }
}
