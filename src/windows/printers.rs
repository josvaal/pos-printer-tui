use serde::Deserialize;

use super::{ps_escape, run_powershell};

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct PrinterInfo {
    pub name: String,
    pub driver_name: String,
    pub port_name: String,
    pub work_offline: bool,
    #[serde(rename = "EnableBIDI")]
    pub enable_bidi: bool,
    pub printer_status: u32,
    pub job_count: u32,
}

impl PrinterInfo {
    pub fn status_label(&self) -> &'static str {
        if self.work_offline {
            "Sin conexión"
        } else {
            match self.printer_status {
                3 => "En línea (Lista)",
                4 => "Imprimiendo",
                5 => "Calentando",
                1 => "Otro / Inactiva",
                2 => "Desconocido",
                _ => "Error / Atención",
            }
        }
    }
}

pub fn parse_printers_json(raw: &str) -> Result<Vec<PrinterInfo>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "null" {
        return Ok(Vec::new());
    }
    if trimmed.starts_with('[') {
        serde_json::from_str::<Vec<PrinterInfo>>(trimmed)
            .map_err(|e| format!("Error parseando lista de impresoras: {}", e))
    } else {
        let single = serde_json::from_str::<PrinterInfo>(trimmed)
            .map_err(|e| format!("Error parseando impresora: {}", e))?;
        Ok(vec![single])
    }
}

pub fn list_printers() -> Result<Vec<PrinterInfo>, String> {
    let script = r#"
        $jobs = @{}
        Get-CimInstance Win32_PrintJob -ErrorAction SilentlyContinue | ForEach-Object {
            $p = ($_.Name -split ',')[0]
            if ($jobs.ContainsKey($p)) { $jobs[$p] = $jobs[$p] + 1 } else { $jobs[$p] = 1 }
        }
        $list = Get-CimInstance Win32_Printer -ErrorAction SilentlyContinue | Select-Object `
            Name, DriverName, PortName,
            @{Name='WorkOffline'; Expression={ [bool]$_.WorkOffline }},
            @{Name='EnableBIDI'; Expression={ [bool]$_.EnableBIDI }},
            @{Name='PrinterStatus'; Expression={ [uint32]$_.PrinterStatus }},
            @{Name='JobCount'; Expression={ if ($jobs.ContainsKey($_.Name)) { [int]$jobs[$_.Name] } else { 0 } }}
        if ($null -eq $list) { '[]' } else { $list | ConvertTo-Json -Compress }
    "#;
    let out = run_powershell(script)?;
    parse_printers_json(&out)
}

pub fn set_work_offline(printer_name: &str, offline: bool) -> Result<String, String> {
    let name = ps_escape(printer_name);
    let val = if offline { "$true" } else { "$false" };
    let script = format!(
        "$p = Get-CimInstance Win32_Printer -Filter \"Name='{}'\"; \
         if (-not $p) {{ throw 'Impresora no encontrada.' }}; \
         Set-CimInstance -InputObject $p -Property @{{ WorkOffline = {} }}",
        name, val
    );
    run_powershell(&script)?;
    Ok(format!("'{}': modo Sin conexión = {}.", printer_name, offline))
}

pub fn set_bidi(printer_name: &str, enable: bool) -> Result<String, String> {
    let name = ps_escape(printer_name);
    let val = if enable { "$true" } else { "$false" };
    let script = format!(
        "$p = Get-CimInstance Win32_Printer -Filter \"Name='{}'\"; \
         if (-not $p) {{ throw 'Impresora no encontrada.' }}; \
         Set-CimInstance -InputObject $p -Property @{{ EnableBIDI = {} }}",
        name, val
    );
    run_powershell(&script)?;
    Ok(format!("'{}': compatibilidad bidireccional = {}.", printer_name, enable))
}

pub fn set_printer_port(printer_name: &str, port_name: &str) -> Result<String, String> {
    let name = ps_escape(printer_name);
    let port = ps_escape(port_name);
    let script = format!(
        "Set-Printer -Name '{}' -PortName '{}'",
        name, port
    );
    run_powershell(&script)?;
    Ok(format!("'{}' movida al puerto {}.", printer_name, port_name))
}

pub fn clear_print_queue(printer_name: &str) -> Result<String, String> {
    let name = ps_escape(printer_name);
    let script = format!(
        "Get-PrintJob -PrinterName '{}' -ErrorAction SilentlyContinue | Remove-PrintJob -ErrorAction SilentlyContinue",
        name
    );
    run_powershell(&script)?;
    Ok(format!("Cola de impresión de '{}' limpiada.", printer_name))
}

/// Auto-Fix completo para una ticketera POS:
/// 1. Quita WorkOffline
/// 2. Desactiva EnableBIDI
/// 3. Si usa puerto TCP/IP, desactiva SNMP; si usa USB, desactiva suspensión selectiva y ahorro en hubs
pub fn auto_fix_printer(printer_name: &str) -> Result<Vec<String>, String> {
    let mut logs = Vec::new();
    logs.push(set_work_offline(printer_name, false)?);
    logs.push(set_bidi(printer_name, false)?);

    let port_name = run_powershell(&format!(
        "(Get-Printer -Name '{}' -ErrorAction SilentlyContinue).PortName",
        ps_escape(printer_name)
    ))
    .unwrap_or_default();

    if port_name.starts_with("IP_") || port_name.chars().filter(|&c| c == '.').count() == 3 {
        if let Ok(msg) = super::network::disable_snmp_on_port(port_name.trim()) {
            logs.push(msg);
        }
    } else {
        let usb_logs = super::usb::apply_usb_power_fixes()?;
        logs.extend(usb_logs);
    }
    Ok(logs)
}

/// Busca un puerto USB00x activo en Windows para regresar una impresora de red a USB.
pub fn find_active_usb_printer_port() -> Option<String> {
    let script = r#"
        $ports = Get-PrinterPort | Where-Object { $_.Name -like 'USB*' } | Sort-Object Name
        $active = $ports | Where-Object { $_.Description -and $_.Description -notlike '*Unknown*' } | Select-Object -First 1
        if ($active) { $active.Name } elseif ($ports) { ($ports | Select-Object -First 1).Name }
    "#;
    run_powershell(script)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Cambia una impresora al puerto USB activo y aplica Auto-Fix completo.
pub fn switch_to_active_usb(printer_name: &str) -> Result<Vec<String>, String> {
    let usb_port = find_active_usb_printer_port()
        .ok_or_else(|| "No se encontró ningún puerto USB00x activo en Windows.".to_string())?;
    let mut logs = vec![set_printer_port(printer_name, &usb_port)?];
    logs.push(set_work_offline(printer_name, false)?);
    logs.push(set_bidi(printer_name, false)?);
    let usb_logs = super::usb::apply_usb_power_fixes()?;
    logs.extend(usb_logs);
    Ok(logs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_single_and_array_printers() {
        let single = r#"{"Name":"POS-80","DriverName":"POS-80 11.3.0.1","PortName":"USB001","WorkOffline":true,"EnableBIDI":false,"PrinterStatus":3,"JobCount":0}"#;
        let parsed = parse_printers_json(single).unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].name, "POS-80");
        assert!(parsed[0].work_offline);
        assert_eq!(parsed[0].status_label(), "Sin conexión");

        let empty = parse_printers_json("").unwrap();
        assert!(empty.is_empty());
    }
}
