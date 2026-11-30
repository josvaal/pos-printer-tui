use std::io::Write;
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::ptr;
use std::str::FromStr;
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use super::escpos::build_test_ticket;
use super::printers::{set_bidi, set_work_offline};
use super::system::to_wide;
use super::{ps_escape, run_powershell};

#[derive(Debug, Clone)]
pub struct DiscoveredPrinter {
    pub ip: String,
    pub port: u16,
    pub latency_ms: u64,
    pub has_web_ui: bool,
    pub manual: bool,
}

pub fn format_tcp_port_name(ip: &str, port: u16) -> String {
    if port == 9100 {
        format!("IP_{}", ip)
    } else {
        format!("IP_{}_{}", ip, port)
    }
}

pub fn parse_ipv4(ip: &str) -> Result<Ipv4Addr, String> {
    Ipv4Addr::from_str(ip.trim()).map_err(|_| format!("Dirección IPv4 inválida: '{}'", ip))
}

pub fn subnet_hosts_24(ip: Ipv4Addr) -> Vec<Ipv4Addr> {
    let [a, b, c, _] = ip.octets();
    (1..=254).map(|d| Ipv4Addr::new(a, b, c, d)).collect()
}

pub fn get_local_ipv4_subnets() -> Result<Vec<Ipv4Addr>, String> {
    let script = r#"
        Get-NetIPAddress -AddressFamily IPv4 -ErrorAction SilentlyContinue |
        Where-Object {
            $_.IPAddress -notlike '127.*' -and
            $_.IPAddress -notlike '169.254.*' -and
            $_.PrefixOrigin -ne 'WellKnown'
        } |
        Select-Object -ExpandProperty IPAddress
    "#;
    let out = run_powershell(script).unwrap_or_default();
    let mut ips = Vec::new();
    for line in out.lines() {
        if let Ok(ip) = Ipv4Addr::from_str(line.trim()) {
            ips.push(ip);
        }
    }
    Ok(ips)
}

/// Escanea las subredes locales /24 en paralelo buscando ticketeras en el puerto indicado (9100).
pub fn scan_lan_printers(port: u16) -> Result<(Vec<String>, Vec<DiscoveredPrinter>), String> {
    let local_ips = get_local_ipv4_subnets()?;
    if local_ips.is_empty() {
        return Err("No se detectaron interfaces IPv4 locales activas.".to_string());
    }

    let subnet_labels: Vec<String> = local_ips
        .iter()
        .map(|ip| {
            let [a, b, c, _] = ip.octets();
            format!("{}.{}.{}.0/24", a, b, c)
        })
        .collect();

    let mut targets = Vec::new();
    for ip in &local_ips {
        for host in subnet_hosts_24(*ip) {
            if !targets.contains(&host) {
                targets.push(host);
            }
        }
    }

    let found = Mutex::new(Vec::new());
    let timeout = Duration::from_millis(220);

    thread::scope(|s| {
        let chunk_size = (targets.len() / 64).max(1);
        for chunk in targets.chunks(chunk_size) {
            let found_ref = &found;
            s.spawn(move || {
                for &ip in chunk {
                    let addr = SocketAddr::from((ip, port));
                    let start = Instant::now();
                    if TcpStream::connect_timeout(&addr, timeout).is_ok() {
                        let latency_ms = start.elapsed().as_millis() as u64;
                        let web_addr = SocketAddr::from((ip, 80));
                        let has_web_ui =
                            TcpStream::connect_timeout(&web_addr, Duration::from_millis(180)).is_ok();
                        if let Ok(mut guard) = found_ref.lock() {
                            guard.push(DiscoveredPrinter {
                                ip: ip.to_string(),
                                port,
                                latency_ms,
                                has_web_ui,
                                manual: false,
                            });
                        }
                    }
                }
            });
        }
    });

    let mut list = found.into_inner().unwrap_or_default();
    list.sort_by(|a, b| {
        let pa = Ipv4Addr::from_str(&a.ip).ok();
        let pb = Ipv4Addr::from_str(&b.ip).ok();
        pa.cmp(&pb)
    });

    Ok((subnet_labels, list))
}

/// Envía un ticket de prueba ESC/POS directamente por socket TCP RAW (sin depender del driver).
pub fn test_and_print_tcp_ticket(ip: &str, port: u16) -> Result<String, String> {
    let ipv4 = parse_ipv4(ip)?;
    let addr = SocketAddr::from((ipv4, port));
    let start = Instant::now();
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(1500))
        .map_err(|e| format!("No se pudo conectar a {}:{} ({})", ip, port, e))?;

    let _ = stream.set_write_timeout(Some(Duration::from_millis(1500)));
    let port_label = format!("{}:{}", ip, port);
    let payload = build_test_ticket("POS-80 (Red TCP/IP)", &port_label);
    stream
        .write_all(&payload)
        .map_err(|e| format!("Error enviando ticket por TCP a {}:{}: {}", ip, port, e))?;
    let _ = stream.flush();

    let ms = start.elapsed().as_millis();
    Ok(format!("Ticket RAW enviado a {}:{} ({} ms).", ip, port, ms))
}

/// Abre la interfaz web embebida de la ticketera en el navegador predeterminado.
pub fn open_printer_web_ui(ip: &str) -> Result<String, String> {
    let _ = parse_ipv4(ip)?;
    let url = format!("http://{}", ip.trim());
    let url_w = to_wide(&url);
    let verb_w = to_wide("open");
    let res = unsafe {
        ShellExecuteW(
            ptr::null_mut(),
            verb_w.as_ptr(),
            url_w.as_ptr(),
            ptr::null(),
            ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if (res as isize) > 32 {
        Ok(format!("Abriendo Web UI: {}", url))
    } else {
        Err(format!("No se pudo abrir el navegador en {}", url))
    }
}

/// Crea o actualiza un Standard TCP/IP Port en Windows en modo RAW con SNMP desactivado.
pub fn ensure_tcpip_port_no_snmp(ip: &str, port: u16) -> Result<String, String> {
    let _ = parse_ipv4(ip)?;
    let port_name = format_tcp_port_name(ip.trim(), port);
    let p_esc = ps_escape(&port_name);
    let ip_esc = ps_escape(ip.trim());

    let script = format!(
        "$existing = Get-CimInstance Win32_TCPIPPrinterPort -Filter \"Name='{}'\" -ErrorAction SilentlyContinue; \
         if ($existing) {{ \
             Set-CimInstance -InputObject $existing -Property @{{ HostAddress='{}'; PortNumber={}; Protocol=1; SNMPEnabled=$false }} \
         }} else {{ \
             New-CimInstance -ClassName Win32_TCPIPPrinterPort -Property @{{ Name='{}'; HostAddress='{}'; PortNumber={}; Protocol=1; SNMPEnabled=$false }} | Out-Null \
         }}",
        p_esc, ip_esc, port, p_esc, ip_esc, port
    );
    run_powershell(&script)?;
    Ok(port_name)
}

/// Desactiva SNMP en un puerto TCP/IP existente (causa #1 de "Sin conexión" en LAN).
pub fn disable_snmp_on_port(port_name: &str) -> Result<String, String> {
    let p_esc = ps_escape(port_name);
    let script = format!(
        "$existing = Get-CimInstance Win32_TCPIPPrinterPort -Filter \"Name='{}'\" -ErrorAction SilentlyContinue; \
         if ($existing) {{ Set-CimInstance -InputObject $existing -Property @{{ SNMPEnabled=$false }}; 'OK' }} else {{ 'SKIP' }}",
        p_esc
    );
    let out = run_powershell(&script)?;
    if out.trim() == "OK" {
        Ok(format!("SNMP desactivado en puerto '{}'.", port_name))
    } else {
        Ok(format!("Puerto '{}' no es Win32_TCPIPPrinterPort.", port_name))
    }
}

pub fn list_installed_drivers() -> Result<Vec<String>, String> {
    let script = "Get-PrinterDriver -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Name";
    let out = run_powershell(script)?;
    let mut drivers: Vec<String> = out
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();
    drivers.sort();
    drivers.dedup();
    Ok(drivers)
}

/// Migra una impresora existente (ej. POS-80 de USB001) a IP fija por Ethernet sin SNMP.
pub fn migrate_printer_to_ip(printer_name: &str, ip: &str, port: u16) -> Result<Vec<String>, String> {
    let port_name = ensure_tcpip_port_no_snmp(ip, port)?;
    let mut logs = vec![format!("Puerto TCP/IP '{}' listo (RAW {}, sin SNMP).", port_name, port)];

    let name_esc = ps_escape(printer_name);
    let port_esc = ps_escape(&port_name);
    run_powershell(&format!("Set-Printer -Name '{}' -PortName '{}'", name_esc, port_esc))?;
    logs.push(format!("'{}' migrada al puerto '{}'.", printer_name, port_name));

    logs.push(set_work_offline(printer_name, false)?);
    logs.push(set_bidi(printer_name, false)?);
    Ok(logs)
}

/// Crea una nueva impresora de red en Windows con puerto TCP/IP RAW sin SNMP ni Bidireccional.
pub fn create_network_printer(
    printer_name: &str,
    driver_name: &str,
    ip: &str,
    port: u16,
) -> Result<Vec<String>, String> {
    if printer_name.trim().is_empty() {
        return Err("El nombre de la impresora no puede estar vacío.".to_string());
    }
    let port_name = ensure_tcpip_port_no_snmp(ip, port)?;
    let mut logs = vec![format!("Puerto TCP/IP '{}' listo (RAW {}, sin SNMP).", port_name, port)];

    let name_esc = ps_escape(printer_name.trim());
    let drv_esc = ps_escape(driver_name);
    let port_esc = ps_escape(&port_name);
    run_powershell(&format!(
        "Add-Printer -Name '{}' -DriverName '{}' -PortName '{}'",
        name_esc, drv_esc, port_esc
    ))?;
    logs.push(format!("Impresora '{}' creada con driver '{}'.", printer_name.trim(), driver_name));

    logs.push(set_work_offline(printer_name.trim(), false)?);
    logs.push(set_bidi(printer_name.trim(), false)?);
    Ok(logs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::net::TcpListener;

    #[test]
    fn test_port_name_and_ipv4_validation() {
        assert_eq!(format_tcp_port_name("192.168.1.200", 9100), "IP_192.168.1.200");
        assert_eq!(format_tcp_port_name("192.168.1.200", 9101), "IP_192.168.1.200_9101");
        assert!(parse_ipv4("192.168.1.50").is_ok());
        assert!(parse_ipv4("999.1.1.1").is_err());
    }

    #[test]
    fn test_subnet_hosts_24() {
        let hosts = subnet_hosts_24(Ipv4Addr::new(192, 168, 10, 42));
        assert_eq!(hosts.len(), 254);
        assert_eq!(hosts[0], Ipv4Addr::new(192, 168, 10, 1));
        assert_eq!(hosts[253], Ipv4Addr::new(192, 168, 10, 254));
    }

    #[test]
    fn test_tcp_raw_ticket_print() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        let handle = thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let mut buf = Vec::new();
            conn.read_to_end(&mut buf).unwrap();
            buf
        });

        let msg = test_and_print_tcp_ticket("127.0.0.1", port).unwrap();
        assert!(msg.contains("Ticket RAW enviado"));
        let received = handle.join().unwrap();
        assert!(received.starts_with(&[0x1B, 0x40]));
        assert!(received.ends_with(&[0x1D, 0x56, 0x42, 0x00]));
    }
}
