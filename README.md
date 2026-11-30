# POS Printer TUI (`pos-printer-tui`)

Aplicación de terminal (TUI) nativa en **Rust** para **Windows x64 (Windows 10 y Windows 11)** diseñada para diagnosticar, reparar y configurar impresoras térmicas (**POS-80**, **58mm**, **50mm**).

## Características

- **`[1] Impresoras`**: Lista impresoras instaladas, estado en vivo (`En línea`, `Sin conexión`, `Error`), puerto, driver, trabajos en cola y acciones rápidas:
  - `f`: **Auto-Fix completo** (quita *Sin conexión*, desactiva compatibilidad bidireccional y optimiza energía USB)
  - `p`: Cambiar puerto (`USB001`, `USB002`, etc.)
  - `o`: Quitar modo *Sin conexión*
  - `b`: Desactivar compatibilidad bidireccional
  - `c`: Limpiar cola de impresión
  - `t`: Imprimir ticket de prueba ESC/POS (80mm con corte de papel)
- **`[2] USB y Puertos`**: Detecta puertos `USB00x` en uso y huérfanos (`d` para eliminar huérfanos) y dispositivos PnP (`USBPRINT`, chips `STMicroelectronics`, errores de descriptor).
- **`[3] Sistema y Registro`**: Estado del servicio `Spooler` (`s` para reiniciar), suspensión selectiva USB (`u` para desactivar) y registro de acciones.
- **`[4] Config. Inicial`**: Asistente paso a paso con el instalador universal `POS Printer Driver Setup .exe` embebido en el binario.
- **Elevación UAC**: Presiona `a` para relanzar como Administrador cuando sea necesario.

## Compilación

```powershell
cargo test --target x86_64-pc-windows-msvc
cargo build --release --target x86_64-pc-windows-msvc
```

El ejecutable portátil se genera en `target\x86_64-pc-windows-msvc\release\pos-printer-tui.exe`.
