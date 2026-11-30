use serde::Deserialize;

use super::{ps_escape, run_powershell};

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct PortInfo {
    pub name: String,
    pub description: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct UsbDeviceInfo {
    pub status: String,
    pub friendly_name: String,
    pub instance_id: String,
}

pub fn parse_ports_json(raw: &str) -> Result<Vec<PortInfo>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "null" {
        return Ok(Vec::new());
    }
    if trimmed.starts_with('[') {
        serde_json::from_str::<Vec<PortInfo>>(trimmed)
            .map_err(|e| format!("Error parseando puertos: {}", e))
    } else {
        let single = serde_json::from_str::<PortInfo>(trimmed)
            .map_err(|e| format!("Error parseando puerto: {}", e))?;
        Ok(vec![single])
    }
}

pub fn parse_usb_devices_json(raw: &str) -> Result<Vec<UsbDeviceInfo>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "null" {
        return Ok(Vec::new());
    }
    if trimmed.starts_with('[') {
        serde_json::from_str::<Vec<UsbDeviceInfo>>(trimmed)
            .map_err(|e| format!("Error parseando dispositivos USB: {}", e))
    } else {
        let single = serde_json::from_str::<UsbDeviceInfo>(trimmed)
            .map_err(|e| format!("Error parseando dispositivo USB: {}", e))?;
        Ok(vec![single])
    }
}

pub fn list_ports() -> Result<Vec<PortInfo>, String> {
    let script = r#"
        Get-PrinterPort | Where-Object { $_.Name -like 'USB*' -or $_.Name -like 'IP_*' -or $_.Name -match '^\d+\.\d+\.\d+\.\d+' } |
        Select-Object Name, @{Name='Description'; Expression={ if ($_.Description) { $_.Description } else { '' } }} |
        ConvertTo-Json -Compress
    "#;
    let out = run_powershell(script)?;
    parse_ports_json(&out)
}

pub fn list_usb_printer_devices() -> Result<Vec<UsbDeviceInfo>, String> {
    let script = r#"
        Get-PnpDevice -Class USB,Printer -ErrorAction SilentlyContinue |
        Where-Object {
            $_.InstanceId -like '*USBPRINT*' -or
            $_.InstanceId -like '*VID_0456&PID_0808*' -or
            $_.InstanceId -like '*VID_0000&PID_0002*' -or
            $_.FriendlyName -like '*POS*' -or
            $_.FriendlyName -like '*Printer*' -or
            $_.FriendlyName -like '*impresora*'
        } |
        Select-Object Status, @{Name='FriendlyName'; Expression={ if ($_.FriendlyName) { $_.FriendlyName } else { $_.InstanceId } }}, InstanceId |
        ConvertTo-Json -Compress; exit 0
    "#;
    let out = run_powershell(script).unwrap_or_default();
    parse_usb_devices_json(&out)
}

pub fn remove_port(port_name: &str) -> Result<String, String> {
    let port = ps_escape(port_name);
    let script = format!("Remove-PrinterPort -Name '{}'", port);
    run_powershell(&script)?;
    Ok(format!("Puerto '{}' eliminado.", port_name))
}

/// Desactiva la suspensión selectiva USB en el plan de energía activo y
/// deshabilita el ahorro de energía en los concentradores raíz USB (si tiene permisos).
pub fn apply_usb_power_fixes() -> Result<Vec<String>, String> {
    let mut logs = Vec::new();
    run_powershell(
        "powercfg /SETACVALUEINDEX SCHEME_CURRENT 2a737441-1930-4402-8d77-b2bebba308a3 48e6b7a6-50f5-4782-a5d4-53bb8f07e226 0; \
         powercfg /SETDCVALUEINDEX SCHEME_CURRENT 2a737441-1930-4402-8d77-b2bebba308a3 48e6b7a6-50f5-4782-a5d4-53bb8f07e226 0; \
         powercfg /SETACTIVE SCHEME_CURRENT",
    )?;
    logs.push("Suspensión selectiva de USB deshabilitada en el plan de energía.".to_string());

    let hub_res = run_powershell(
        "$hubs = Get-CimInstance -Namespace root\\wmi -ClassName MSPower_DeviceEnable -ErrorAction SilentlyContinue | \
         Where-Object { $_.InstanceName -like 'USB\\ROOT_HUB*' }; \
         foreach ($h in $hubs) { $h.Enable = $false; Set-CimInstance -InputObject $h -ErrorAction SilentlyContinue }",
    );
    match hub_res {
        Ok(_) => logs.push("Ahorro de energía en concentradores raíz USB desactivado.".to_string()),
        Err(_) => logs.push("Nota: ejecuta como Admin para desactivar ahorro en concentradores USB.".to_string()),
    }

    Ok(logs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_ports_and_devices() {
        let ports = r#"[{"Name":"USB001","Description":"UnknownPrinter"},{"Name":"USB002","Description":"Puerto virtual"}]"#;
        let parsed = parse_ports_json(ports).unwrap();
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].name, "USB001");

        let dev = r#"{"Status":"OK","FriendlyName":"STMicroelectronics USB POS Printer","InstanceId":"USB\\VID_0456&PID_0808\\123"}"#;
        let parsed_dev = parse_usb_devices_json(dev).unwrap();
        assert_eq!(parsed_dev.len(), 1);
        assert_eq!(parsed_dev[0].status, "OK");
    }
}
