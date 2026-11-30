use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::ptr;

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::Security::{
    GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use super::run_powershell;

#[derive(Debug, Clone, Default)]
pub struct SystemStatus {
    pub is_admin: bool,
    pub spooler_running: bool,
    pub usb_selective_suspend_disabled: Option<bool>,
}

pub fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

/// Verifica si el proceso actual se ejecuta con privilegios de Administrador.
pub fn is_elevated() -> bool {
    unsafe {
        let mut token: HANDLE = ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut size: u32 = 0;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            &mut elevation as *mut _ as *mut _,
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut size,
        );
        CloseHandle(token);
        ok != 0 && elevation.TokenIsElevated != 0
    }
}

/// Relanza el ejecutable actual solicitando elevación UAC ("runas").
pub fn relaunch_as_admin() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("Error obteniendo ruta del exe: {}", e))?;
    let exe_w = to_wide(&exe.to_string_lossy());
    let verb_w = to_wide("runas");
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
        Ok(())
    } else {
        Err("No se pudo relanzar como Administrador (UAC cancelado o bloqueado).".to_string())
    }
}

pub fn get_system_status() -> SystemStatus {
    let is_admin = is_elevated();
    let spooler_running = run_powershell("(Get-Service -Name Spooler).Status -eq 'Running'")
        .map(|s| s.eq_ignore_ascii_case("True"))
        .unwrap_or(false);

    let usb_selective_suspend_disabled = run_powershell(
        "$out = powercfg /QUERY SCHEME_CURRENT 2a737441-1930-4402-8d77-b2bebba308a3 48e6b7a6-50f5-4782-a5d4-53bb8f07e226; \
         if ($out -match '0x00000000') { 'True' } else { 'False' }",
    )
    .ok()
    .map(|s| s.eq_ignore_ascii_case("True"));

    SystemStatus {
        is_admin,
        spooler_running,
        usb_selective_suspend_disabled,
    }
}

pub fn restart_spooler() -> Result<String, String> {
    run_powershell("Restart-Service -Name Spooler -Force")?;
    Ok("Servicio Cola de impresión (Spooler) reiniciado.".to_string())
}
