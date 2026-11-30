use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, List, ListItem, ListState, Paragraph, Tabs, Wrap};
use ratatui::Frame;

use crate::app::{App, Tab};

pub fn render(f: &mut Frame, app: &App) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Min(10),
            Constraint::Length(3),
        ])
        .split(f.area());

    render_header(f, app, chunks[0]);

    match app.tab {
        Tab::Printers => render_printers_tab(f, app, chunks[1]),
        Tab::UsbPorts => render_usb_tab(f, app, chunks[1]),
        Tab::SystemLog => render_system_tab(f, app, chunks[1]),
        Tab::Setup => render_setup_tab(f, app, chunks[1]),
    }

    render_footer(f, app, chunks[2]);

    if app.port_modal_open {
        render_port_modal(f, app);
    }
}

fn render_header(f: &mut Frame, app: &App, area: Rect) {
    let titles = vec![
        " [1] Impresoras ",
        " [2] USB y Puertos ",
        " [3] Sistema y Registro ",
        " [4] Config. Inicial ",
    ];
    let selected = match app.tab {
        Tab::Printers => 0,
        Tab::UsbPorts => 1,
        Tab::SystemLog => 2,
        Tab::Setup => 3,
    };

    let admin_badge = if app.system.is_admin {
        Span::styled(" [ADMIN] ", Style::default().fg(Color::Black).bg(Color::Green).add_modifier(Modifier::BOLD))
    } else {
        Span::styled(" [ESTÁNDAR - 'a' Admin] ", Style::default().fg(Color::Black).bg(Color::Yellow).add_modifier(Modifier::BOLD))
    };

    let block = Block::default()
        .borders(Borders::ALL)
        .title(Line::from(vec![
            Span::styled(" POS Printer TUI ", Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD)),
            admin_badge,
        ]));

    let tabs = Tabs::new(titles)
        .block(block)
        .select(selected)
        .style(Style::default().fg(Color::Gray))
        .highlight_style(Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD));

    f.render_widget(tabs, area);
}

fn render_printers_tab(f: &mut Frame, app: &App, area: Rect) {
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(48), Constraint::Percentage(52)])
        .split(area);

    let items: Vec<ListItem> = if app.printers.is_empty() {
        vec![ListItem::new("No se encontraron impresoras.")]
    } else {
        app.printers
            .iter()
            .map(|p| {
                let (icon, color) = if p.work_offline {
                    ("○", Color::Red)
                } else if p.printer_status == 3 || p.printer_status == 4 {
                    ("●", Color::Green)
                } else {
                    ("▲", Color::Yellow)
                };
                ListItem::new(Line::from(vec![
                    Span::styled(format!("{} ", icon), Style::default().fg(color)),
                    Span::styled(&p.name, Style::default().add_modifier(Modifier::BOLD)),
                    Span::styled(format!("  [{}]", p.port_name), Style::default().fg(Color::DarkGray)),
                ]))
            })
            .collect()
    };

    let list = List::new(items)
        .block(Block::default().borders(Borders::ALL).title(" Impresoras instaladas "))
        .highlight_style(Style::default().bg(Color::DarkGray).add_modifier(Modifier::BOLD))
        .highlight_symbol("▶ ");

    let mut state = ListState::default();
    if !app.printers.is_empty() {
        state.select(Some(app.selected_printer));
    }
    f.render_stateful_widget(list, cols[0], &mut state);

    let detail_lines = if let Some(p) = app.current_printer() {
        let offline_color = if p.work_offline { Color::Red } else { Color::Green };
        let bidi_color = if p.enable_bidi { Color::Yellow } else { Color::Green };
        vec![
            Line::from(vec![Span::styled("Nombre: ", Style::default().fg(Color::Cyan)), Span::raw(&p.name)]),
            Line::from(vec![Span::styled("Estado: ", Style::default().fg(Color::Cyan)), Span::styled(p.status_label(), Style::default().fg(offline_color).add_modifier(Modifier::BOLD))]),
            Line::from(vec![Span::styled("Puerto: ", Style::default().fg(Color::Cyan)), Span::raw(&p.port_name)]),
            Line::from(vec![Span::styled("Driver: ", Style::default().fg(Color::Cyan)), Span::raw(&p.driver_name)]),
            Line::from(vec![
                Span::styled("Bidireccional: ", Style::default().fg(Color::Cyan)),
                Span::styled(if p.enable_bidi { "Habilitada (desactivar)" } else { "Deshabilitada (Óptimo)" }, Style::default().fg(bidi_color)),
            ]),
            Line::from(vec![Span::styled("Trabajos en cola: ", Style::default().fg(Color::Cyan)), Span::raw(p.job_count.to_string())]),
            Line::from(""),
            Line::from(Span::styled("Acciones rápidas:", Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD))),
            Line::from("  [f] Auto-Fix completo (Online + Sin Bidi + USB)"),
            Line::from("  [p] Cambiar puerto (USB001 / USB002...)"),
            Line::from("  [o] Quitar modo Sin conexión"),
            Line::from("  [b] Desactivar compatibilidad bidireccional"),
            Line::from("  [c] Limpiar cola de impresión"),
            Line::from("  [t] Imprimir ticket de prueba ESC/POS"),
        ]
    } else {
        vec![Line::from("Selecciona una impresora para ver sus detalles.")]
    };

    let detail = Paragraph::new(detail_lines)
        .block(Block::default().borders(Borders::ALL).title(" Detalles y Diagnóstico "))
        .wrap(Wrap { trim: false });
    f.render_widget(detail, cols[1]);
}

fn render_usb_tab(f: &mut Frame, app: &App, area: Rect) {
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(45), Constraint::Percentage(55)])
        .split(area);

    let port_items: Vec<ListItem> = if app.ports.is_empty() {
        vec![ListItem::new("No hay puertos USB/IP detectados.")]
    } else {
        app.ports
            .iter()
            .map(|pt| {
                let in_use = app.is_port_in_use(&pt.name);
                let tag = if in_use { "EN USO" } else { "HUÉRFANO" };
                let color = if in_use { Color::Green } else { Color::Yellow };
                ListItem::new(Line::from(vec![
                    Span::styled(format!("[{}] ", tag), Style::default().fg(color)),
                    Span::styled(&pt.name, Style::default().add_modifier(Modifier::BOLD)),
                    Span::styled(format!(" ({})", pt.description), Style::default().fg(Color::DarkGray)),
                ]))
            })
            .collect()
    };

    let port_list = List::new(port_items)
        .block(Block::default().borders(Borders::ALL).title(" Puertos de impresora "))
        .highlight_style(Style::default().bg(Color::DarkGray).add_modifier(Modifier::BOLD))
        .highlight_symbol("▶ ");

    let mut state = ListState::default();
    if !app.ports.is_empty() {
        state.select(Some(app.selected_port));
    }
    f.render_stateful_widget(port_list, cols[0], &mut state);

    let dev_lines: Vec<Line> = if app.usb_devices.is_empty() {
        vec![Line::from("No se detectaron dispositivos USB de ticketera.")]
    } else {
        app.usb_devices
            .iter()
            .flat_map(|d| {
                let color = if d.status.eq_ignore_ascii_case("OK") {
                    Color::Green
                } else {
                    Color::Red
                };
                vec![
                    Line::from(vec![
                        Span::styled(format!("[{}] ", d.status), Style::default().fg(color).add_modifier(Modifier::BOLD)),
                        Span::raw(&d.friendly_name),
                    ]),
                    Line::from(Span::styled(format!("    {}", d.instance_id), Style::default().fg(Color::DarkGray))),
                ]
            })
            .collect()
    };

    let devs = Paragraph::new(dev_lines)
        .block(Block::default().borders(Borders::ALL).title(" Dispositivos USB PnP "))
        .wrap(Wrap { trim: false });
    f.render_widget(devs, cols[1]);
}

fn render_system_tab(f: &mut Frame, app: &App, area: Rect) {
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(8), Constraint::Min(6)])
        .split(area);

    let spooler_span = if app.system.spooler_running {
        Span::styled("En ejecución", Style::default().fg(Color::Green).add_modifier(Modifier::BOLD))
    } else {
        Span::styled("Detenido", Style::default().fg(Color::Red).add_modifier(Modifier::BOLD))
    };

    let usb_span = match app.system.usb_selective_suspend_disabled {
        Some(true) => Span::styled("Deshabilitada (Óptimo)", Style::default().fg(Color::Green)),
        Some(false) => Span::styled("Habilitada (Puede desconectar POS-80)", Style::default().fg(Color::Red)),
        None => Span::styled("Desconocido", Style::default().fg(Color::Yellow)),
    };

    let sys_lines = vec![
        Line::from(vec![Span::styled("Cola de impresión (Spooler): ", Style::default().fg(Color::Cyan)), spooler_span]),
        Line::from(vec![Span::styled("Suspensión selectiva USB:   ", Style::default().fg(Color::Cyan)), usb_span]),
        Line::from(""),
        Line::from("Atajos: [s] Reiniciar Spooler   [u] Optimizar energía USB   [r] Refrescar"),
    ];

    let sys_box = Paragraph::new(sys_lines)
        .block(Block::default().borders(Borders::ALL).title(" Estado del Sistema "));
    f.render_widget(sys_box, rows[0]);

    let log_items: Vec<ListItem> = app
        .logs
        .iter()
        .rev()
        .map(|l| ListItem::new(l.as_str()))
        .collect();
    let log_list = List::new(log_items)
        .block(Block::default().borders(Borders::ALL).title(" Registro de acciones "));
    f.render_widget(log_list, rows[1]);
}

fn render_footer(f: &mut Frame, app: &App, area: Rect) {
    let busy_tag = if app.busy { " [Procesando...] " } else { "" };
    let shortcuts = match app.tab {
        Tab::Printers => "Tab: Pestaña | ↑↓: Mover | f: Auto-Fix | p: Puerto | t: Ticket | r: Refrescar | q: Salir",
        Tab::UsbPorts => "Tab: Pestaña | ↑↓: Mover | d: Borrar huérfano | u: Optimizar USB | r: Refrescar | q: Salir",
        Tab::SystemLog => "Tab: Pestaña | s: Reiniciar Spooler | u: Optimizar USB | r: Refrescar | q: Salir",
        Tab::Setup => "Tab: Pestaña | ↑↓: Elegir paso | Enter: Ejecutar paso | r: Refrescar | q: Salir",
    };

    let footer = Paragraph::new(vec![
        Line::from(vec![
            Span::styled(busy_tag, Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD)),
            Span::raw(&app.status_msg),
        ]),
        Line::from(Span::styled(shortcuts, Style::default().fg(Color::DarkGray))),
    ])
    .block(Block::default().borders(Borders::ALL));

    f.render_widget(footer, area);
}

fn render_setup_tab(f: &mut Frame, app: &App, area: Rect) {
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .split(area);

    let steps = [
        ("1. Instalar Driver Universal (80mm / 50mm)", "Abre POS Printer Driver Setup .exe embebido."),
        ("2. Optimizar Energía USB", "Desactiva suspensión selectiva y ahorro en hubs."),
        ("3. Aplicar Auto-Fix a la ticketera", "Quita Sin conexión, desactiva Bidireccional."),
        ("4. Imprimir Ticket de Prueba ESC/POS", "Verifica comunicación y corte de papel."),
    ];

    let items: Vec<ListItem> = steps
        .iter()
        .enumerate()
        .map(|(i, (title, _))| {
            let check = if app.setup_done[i] { "[✓]" } else { "[ ]" };
            let color = if app.setup_done[i] { Color::Green } else { Color::White };
            ListItem::new(Line::from(vec![
                Span::styled(format!("{} ", check), Style::default().fg(color).add_modifier(Modifier::BOLD)),
                Span::raw(*title),
            ]))
        })
        .collect();

    let list = List::new(items)
        .block(Block::default().borders(Borders::ALL).title(" Asistente de Configuración Inicial "))
        .highlight_style(Style::default().bg(Color::DarkGray).add_modifier(Modifier::BOLD))
        .highlight_symbol("▶ ");

    let mut state = ListState::default();
    state.select(Some(app.setup_step));
    f.render_stateful_widget(list, cols[0], &mut state);

    let (_, desc) = steps[app.setup_step];
    let guide_lines = vec![
        Line::from(Span::styled("Descripción del paso:", Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD))),
        Line::from(desc),
        Line::from(""),
        Line::from(Span::styled("Recomendaciones para ticketeras POS:", Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD))),
        Line::from("• Conecta la ticketera en un puerto USB 2.0 (negro) trasero."),
        Line::from("• No cambies de puerto USB después de instalar el driver."),
        Line::from("• Presiona [Enter] para ejecutar el paso seleccionado."),
    ];

    let guide = Paragraph::new(guide_lines)
        .block(Block::default().borders(Borders::ALL).title(" Guía Rápida "))
        .wrap(Wrap { trim: false });
    f.render_widget(guide, cols[1]);
}

fn render_port_modal(f: &mut Frame, app: &App) {
    let area = centered_rect(50, 50, f.area());
    f.render_widget(Clear, area);

    let items: Vec<ListItem> = app
        .ports
        .iter()
        .map(|pt| ListItem::new(format!("{}  ({})", pt.name, pt.description)))
        .collect();

    let list = List::new(items)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Seleccionar puerto (Enter confirmar / Esc cancelar) ")
                .style(Style::default().bg(Color::Black)),
        )
        .highlight_style(Style::default().bg(Color::Cyan).fg(Color::Black).add_modifier(Modifier::BOLD))
        .highlight_symbol("▶ ");

    let mut state = ListState::default();
    if !app.ports.is_empty() {
        state.select(Some(app.modal_port_idx));
    }
    f.render_stateful_widget(list, area, &mut state);
}

fn centered_rect(percent_x: u16, percent_y: u16, r: Rect) -> Rect {
    let popup_layout = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(r);

    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(popup_layout[1])[1]
}
