use std::ptr;

use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::Graphics::Printing::{
    ClosePrinter, EndDocPrinter, EndPagePrinter, StartDocPrinterW, StartPagePrinter,
    WritePrinter, DOC_INFO_1W,
};

#[link(name = "winspool")]
extern "system" {
    fn OpenPrinterW(
        pPrinterName: *const u16,
        phPrinter: *mut HANDLE,
        pDefault: *const core::ffi::c_void,
    ) -> i32;
}

use super::system::to_wide;

/// Genera los bytes ESC/POS para un ticket de prueba de 80mm con corte de papel.
pub fn build_test_ticket(printer_name: &str, port_name: &str) -> Vec<u8> {
    let mut data: Vec<u8> = Vec::new();
    // ESC @ (Inicializar impresora)
    data.extend_from_slice(&[0x1B, 0x40]);
    // ESC a 1 (Centrar)
    data.extend_from_slice(&[0x1B, 0x61, 0x01]);
    // ESC E 1 (Negrita ON)
    data.extend_from_slice(&[0x1B, 0x45, 0x01]);
    data.extend_from_slice(b"=== PRUEBA DE IMPRESION ===\n");
    // ESC E 0 (Negrita OFF)
    data.extend_from_slice(&[0x1B, 0x45, 0x00]);
    data.extend_from_slice(b"POS Printer TUI (Windows x64)\n\n");

    // ESC a 0 (Alinear izquierda)
    data.extend_from_slice(&[0x1B, 0x61, 0x00]);
    data.extend_from_slice(format!("Impresora: {}\n", printer_name).as_bytes());
    data.extend_from_slice(format!("Puerto:    {}\n", port_name).as_bytes());
    data.extend_from_slice(b"Estado:    Comunicacion OK\n");
    data.extend_from_slice(b"--------------------------------\n");
    data.extend_from_slice(b"Si lees este ticket, la POS-80\n");
    data.extend_from_slice(b"esta configurada correctamente.\n\n\n\n");

    // GS V 66 0 (Corte parcial con avance)
    data.extend_from_slice(&[0x1D, 0x56, 0x42, 0x00]);
    data
}

/// Envía datos RAW directamente a la impresora usando winspool.drv.
pub fn print_test_ticket(printer_name: &str, port_name: &str) -> Result<String, String> {
    let payload = build_test_ticket(printer_name, port_name);
    let mut printer_w = to_wide(printer_name);
    let mut doc_name_w = to_wide("POS Printer TUI - Ticket de Prueba");
    let mut datatype_w = to_wide("RAW");

    unsafe {
        let mut handle: HANDLE = ptr::null_mut();
        if OpenPrinterW(printer_w.as_mut_ptr(), &mut handle, ptr::null_mut()) == 0 {
            return Err(format!("No se pudo abrir la impresora '{}'.", printer_name));
        }

        let doc_info = DOC_INFO_1W {
            pDocName: doc_name_w.as_mut_ptr(),
            pOutputFile: ptr::null_mut(),
            pDatatype: datatype_w.as_mut_ptr(),
        };

        let job_id = StartDocPrinterW(handle, 1, &doc_info);
        if job_id == 0 {
            ClosePrinter(handle);
            return Err("No se pudo iniciar el documento de impresión (StartDocPrinterW).".to_string());
        }

        if StartPagePrinter(handle) == 0 {
            EndDocPrinter(handle);
            ClosePrinter(handle);
            return Err("No se pudo iniciar la página de impresión.".to_string());
        }

        let mut written: u32 = 0;
        let ok = WritePrinter(
            handle,
            payload.as_ptr() as *const _,
            payload.len() as u32,
            &mut written,
        );

        EndPagePrinter(handle);
        EndDocPrinter(handle);
        ClosePrinter(handle);

        if ok == 0 || written == 0 {
            return Err("Error al escribir bytes ESC/POS en la impresora.".to_string());
        }
    }

    Ok(format!("Ticket de prueba enviado a '{}'.", printer_name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ticket_contains_init_and_cut() {
        let bytes = build_test_ticket("POS-80", "USB001");
        assert!(bytes.starts_with(&[0x1B, 0x40]));
        assert!(bytes.ends_with(&[0x1D, 0x56, 0x42, 0x00]));
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.contains("POS-80"));
        assert!(text.contains("USB001"));
    }
}
