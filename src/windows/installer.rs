use std::fs;
use std::path::PathBuf;
use std::ptr;

use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use super::system::to_wide;

const INSTALLER_BYTES: &[u8] = include_bytes!("../../assets/POS_Printer_Driver_Setup.exe");

fn installer_target_path() -> PathBuf {
    std::env::temp_dir()
        .join("pos-printer-tui")
        .join("POS_Printer_Driver_Setup.exe")
}

/// Extrae el instalador universal embebido a %TEMP%\pos-printer-tui\ y lo ejecuta.
pub fn launch_driver_installer() -> Result<String, String> {
    let target = installer_target_path();
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("No se pudo crear carpeta temporal: {}", e))?;
    }

    let needs_write = match fs::metadata(&target) {
        Ok(meta) => meta.len() != INSTALLER_BYTES.len() as u64,
        Err(_) => true,
    };

    if needs_write {
        fs::write(&target, INSTALLER_BYTES)
            .map_err(|e| format!("No se pudo extraer el instalador: {}", e))?;
    }

    let exe_w = to_wide(&target.to_string_lossy());
    let verb_w = to_wide("open");
    let res = unsafe {
        ShellExecuteW(
            ptr::null_mut(),
            verb_w.as_ptr(),
            exe_w.as_ptr(),
            ptr::null(),
            ptr::null(),
            SW_SHOWNORMAL,
        )
    };

    if (res as isize) > 32 {
        Ok("Instalador universal de drivers iniciado.".to_string())
    } else {
        Err("No se pudo iniciar el instalador de drivers.".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_embedded_installer_is_valid_pe() {
        assert!(INSTALLER_BYTES.len() > 1_000_000);
        assert_eq!(&INSTALLER_BYTES[0..2], b"MZ");
    }
}
