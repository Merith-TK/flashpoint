/// Flashpoint device management CLI.
///
/// Communicates with the device over UART using the Flashpoint protocol.
/// Provides: console, reboot, list/push/pull file transfer.
/// Lua REPL is accessed via `flashpoint console` then typing `lua`.

mod protocol;
mod serial;

use clap::{Parser, Subcommand};
use std::path::PathBuf;

// ─── CLI ─────────────────────────────────────────────────────────────────────

#[derive(Parser)]
#[command(
    name = "flashpoint",
    about = "Flashpoint device management",
    version
)]
struct Cli {
    /// Serial port (auto-detects if omitted)
    #[arg(long, global = true)]
    port: Option<String>,

    /// Baud rate (default: 115200)
    #[arg(long, global = true)]
    baud: Option<u32>,

    /// Do not auto-negotiate a faster baud rate for push/pull
    /// (needed when the serial path cannot change rate, e.g. a
    /// TCP serial bridge fixed at 115200)
    #[arg(long, global = true)]
    no_negotiate: bool,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Open interactive serial console (raw passthrough, Ctrl+Q Q to exit)
    Console,

    /// Reboot the device
    Reboot {
        /// Reboot into recovery mode
        #[arg(long)]
        recovery: bool,
    },

    /// List files on the device SD card
    List {
        /// Directory path (default: root)
        path: Option<String>,
    },

    /// Upload a file to the device
    Push {
        /// Local file path
        local: PathBuf,

        /// Device destination path (default: same filename at root)
        #[arg(long)]
        device: Option<String>,
    },

    /// Download a file from the device
    Pull {
        /// Device file path
        device: String,

        /// Local destination path (default: ./<filename>)
        #[arg(long)]
        local: Option<PathBuf>,
    },

    /// Rename/move a file on the device
    Mv {
        /// Source path on device
        src: String,

        /// Destination path on device
        dst: String,
    },

    /// Copy a file or directory on the device (recursive)
    Cp {
        /// Source path on device
        src: String,

        /// Destination path on device
        dst: String,
    },

    /// Edit a file on the device (pulls to local, opens editor, pushes back)
    Edit {
        /// Device file path
        file: String,
    },

    /// Execute a Lua file on the device
    Exec {
        /// Device file path
        file: String,
    },
}

// ─── Main ────────────────────────────────────────────────────────────────────

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();

    // Resolve serial port
    let port_name = serial::resolve_port(cli.port.as_deref())?;
    let baud = cli.baud.unwrap_or(115200);

    match cli.command {
        Command::Console => commands::console(&port_name, baud),
        Command::Reboot { recovery } => commands::reboot(&port_name, baud, recovery),
        Command::List { path } => commands::list(&port_name, baud, path),
        Command::Push { local, device } => commands::push(&port_name, baud, &local, device.as_deref(), cli.no_negotiate),
        Command::Pull { device, local } => commands::pull(&port_name, baud, &device, local.as_deref(), cli.no_negotiate),
        Command::Mv { src, dst } => commands::mv(&port_name, baud, &src, &dst),
        Command::Cp { src, dst } => commands::cp(&port_name, baud, &src, &dst),
        Command::Edit { file } => commands::edit(&port_name, baud, &file),
        Command::Exec { file } => commands::exec(&port_name, baud, &file),
    }
}

// ─── Commands ────────────────────────────────────────────────────────────────

mod commands {
    use super::*;
    use crate::serial::SerialConnection;
    use crate::protocol;

    /// Open a serial connection and handshake with the device protocol.
    /// Tries to detect a banner (new boot), then sends Ping to confirm.
    fn connect_protocol(port: &str, baud: u32) -> Result<SerialConnection, Box<dyn std::error::Error>> {
        let mut conn = SerialConnection::open(port, baud)?;
        // Try to catch a banner (may or may not be there)
        let _ = conn.wait_for_banner(std::time::Duration::from_millis(200))?;
        // Handshake with Ping
        conn.handshake()?;
        Ok(conn)
    }

    /// Auto-negotiate a faster baud rate for bulk transfer.
    ///
    /// Tries 921600, 460800, 230400 in order: sends SetBaud at the
    /// current rate, waits for OK, switches locally, and verifies with
    /// Ping at the new rate. On failure it falls back to the previous
    /// rate (verifying the device is still there) and tries the next
    /// candidate. Returns the negotiated rate, or `current` if no
    /// candidate worked. Only called when the user did not pin --baud.
    fn negotiate_baud(conn: &mut SerialConnection, current: u32) -> u32 {
        if current != 115200 {
            return current;
        }
        for candidate in [921_600u32, 460_800, 230_400] {
            if conn
                .send_command(protocol::Cmd::SetBaud, &candidate.to_le_bytes())
                .is_err()
            {
                break;
            }
            match conn.recv_response(std::time::Duration::from_secs(2)) {
                Ok(Some(pkt)) if pkt.cmd == protocol::Cmd::Ok => {}
                _ => break, // device does not support SetBaud; stay put
            }
            // Device switches 100ms after OK.
            std::thread::sleep(std::time::Duration::from_millis(150));
            if conn.set_baud_rate(candidate).is_err() {
                let _ = conn.set_baud_rate(current);
                break;
            }
            if conn.handshake().is_ok() {
                eprintln!("Negotiated baud: {}", candidate);
                return candidate;
            }
            // Candidate failed: device may or may not have switched.
            // Try to get back to the known rate before giving up.
            let _ = conn.set_baud_rate(current);
            if conn.handshake().is_ok() {
                continue;
            }
            // Device is presumably at the candidate rate but not
            // answering Ping; restore it blindly.
            let _ = conn.set_baud_rate(candidate);
            let _ = conn.send_command(protocol::Cmd::SetBaud, &current.to_le_bytes());
            std::thread::sleep(std::time::Duration::from_millis(150));
            let _ = conn.set_baud_rate(current);
            break;
        }
        current
    }

    /// Return the device to 115200 after a negotiated transfer so the
    /// next console/CLI session finds it at the default rate.
    fn restore_baud(conn: &mut SerialConnection, negotiated: u32) {
        if negotiated == 115200 {
            return;
        }
        let _ = conn.send_command(protocol::Cmd::SetBaud, &115200u32.to_le_bytes());
        let _ = conn.recv_response(std::time::Duration::from_secs(2));
        std::thread::sleep(std::time::Duration::from_millis(150));
        let _ = conn.set_baud_rate(115200);
    }

    pub fn console(port: &str, baud: u32) -> Result<(), Box<dyn std::error::Error>> {
        let mut conn = SerialConnection::open(port, baud)?;
        println!("Connecting to device on {}...", port);

        // Give the device a moment to send its banner, then start raw passthrough.
        // Don't consume the banner — the raw loop will display it.
        std::thread::sleep(std::time::Duration::from_millis(500));

        println!("Connected. Press Ctrl+Q Q to exit.\n");

        let _raw = RawTerminal::new()?;

        // Simple state: track if previous byte was Ctrl+Q
        let mut ctrl_q_pending = false;

        loop {
            // Read from device → stdout
            if let Some(data) = conn.try_read()? {
                use std::io::Write;
                std::io::stdout().write_all(&data)?;
                std::io::stdout().flush()?;
            }

            // Read stdin → device
            if let Some(byte) = try_read_byte() {
                if ctrl_q_pending {
                    if byte == b'q' || byte == b'Q' {
                        println!("\nDisconnected.");
                        return Ok(());
                    }
                    // Not 'q' after Ctrl+Q — send the Ctrl+Q and this byte
                    if let Err(e) = conn.write_all(&[0x11, byte]) {
                        return Err(format!("\nWrite error: {}", e).into());
                    }
                    ctrl_q_pending = false;
                } else if byte == 0x11 {
                    // Ctrl+Q — start of exit sequence
                    ctrl_q_pending = true;
                } else {
                    if let Err(e) = conn.write_all(&[byte]) {
                        return Err(format!("\nWrite error: {}", e).into());
                    }
                }
            }

            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    pub fn reboot(port: &str, baud: u32, recovery: bool) -> Result<(), Box<dyn std::error::Error>> {
        let mut conn = SerialConnection::open(port, baud)?;
        conn.wait_for_banner(std::time::Duration::from_secs(3))?;

        let flag: u8 = if recovery { 1 } else { 0 };
        conn.send_command(protocol::Cmd::Reboot, &[flag])?;
        println!("Reboot command sent{}.", if recovery { " (recovery mode)" } else { "" });

        // Drop the old connection (device is rebooting)
        drop(conn);

        if recovery {
            // Wait for device to reboot, then reconnect and catch the recovery gate.
            // The gate listens for any UART byte for ~5 seconds.
            println!("Waiting for device to reboot...");
            std::thread::sleep(std::time::Duration::from_secs(4));

            // Reconnect and immediately send a byte to trigger the gate
            let mut conn = SerialConnection::open(port, baud)?;
            conn.write_all(&[0x00])?; // any byte triggers the gate
            std::thread::sleep(std::time::Duration::from_millis(100));

            // Now try to handshake with the protocol handler
            match conn.handshake() {
                Ok(()) => println!("Device in protocol mode."),
                Err(_) => {
                    // Try sending sync bytes again
                    conn.write_all(&[0xAA, 0x55, 0x03, 0x00, 0x00])?;
                    std::thread::sleep(std::time::Duration::from_millis(500));
                    match conn.handshake() {
                        Ok(()) => println!("Device in protocol mode."),
                        Err(_) => eprintln!("Could not detect protocol mode. Device may be in on-device recovery UI."),
                    }
                }
            }
        }

        Ok(())
    }

    pub fn list(port: &str, baud: u32, path: Option<String>) -> Result<(), Box<dyn std::error::Error>> {
        let mut conn = connect_protocol(port, baud)?;

        let path = path.unwrap_or_default();
        let path_bytes = path.as_bytes();
        let mut payload = Vec::with_capacity(2 + path_bytes.len());
        payload.extend_from_slice(&(path_bytes.len() as u16).to_le_bytes());
        payload.extend_from_slice(path_bytes);

        conn.send_command(protocol::Cmd::FsList, &payload)?;
        match conn.recv_response(std::time::Duration::from_secs(3)) {
            Ok(Some(pkt)) if pkt.cmd == protocol::Cmd::Data => {
                let data = pkt.payload();
                if data.len() < 4 {
                    println!("(empty)");
                    return Ok(());
                }
                let count = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
                let mut pos = 4;
                println!("{:>10}  {:<30}  {}", "SIZE", "NAME", "TYPE");
                println!("{:>10}  {:<30}  {}", "----", "----", "----");
                for _ in 0..count {
                    if pos + 2 > data.len() { break; }
                    let name_len = u16::from_le_bytes([data[pos], data[pos + 1]]) as usize;
                    pos += 2;
                    if pos + name_len + 1 + 8 > data.len() { break; }
                    let name = String::from_utf8_lossy(&data[pos..pos + name_len]);
                    pos += name_len;
                    let is_dir = data[pos] != 0;
                    pos += 1;
                    let size = u64::from_le_bytes(data[pos..pos + 8].try_into().unwrap());
                    pos += 8;

                    let type_str = if is_dir { "dir" } else { "file" };
                    if is_dir {
                        println!("{:>10}  {}/ {type_str}", "", name);
                    } else {
                        println!("{:>10}  {:<30}  {type_str}", format_size(size), name);
                    }
                }
            }
            Ok(Some(pkt)) if pkt.cmd == protocol::Cmd::Err => {
                return Err(format!("Error: {}", parse_err_msg(&pkt)).into());
            }
            _ => {
                return Err("No response from device.".into());
            }
        }

        Ok(())
    }

    pub fn push(port: &str, baud: u32, local: &PathBuf, device: Option<&str>, no_negotiate: bool) -> Result<(), Box<dyn std::error::Error>> {
        let data = std::fs::read(local)?;
        let device_path = device.unwrap_or_else(|| local.file_name().unwrap().to_str().unwrap());

        println!("Uploading {} ({} bytes) to {}...", local.display(), data.len(), device_path);

        let mut conn = connect_protocol(port, baud)?;
        let negotiated = if no_negotiate { baud } else { negotiate_baud(&mut conn, baud) };
        let result = push_inner(&mut conn, &data, device_path);
        restore_baud(&mut conn, negotiated);
        result
    }

    fn push_inner(conn: &mut SerialConnection, data: &[u8], device_path: &str) -> Result<(), Box<dyn std::error::Error>> {
        let data: Vec<u8> = data.to_vec();

        // Build FS_WRITE payload: path_len(u16) + path + size(u64) + crc(u32)
        let path_bytes = device_path.as_bytes();
        let file_crc = crc::Crc::<u32>::new(&crc::CRC_32_ISO_HDLC).checksum(&data);
        let mut payload = Vec::with_capacity(2 + path_bytes.len() + 8 + 4);
        payload.extend_from_slice(&(path_bytes.len() as u16).to_le_bytes());
        payload.extend_from_slice(path_bytes);
        payload.extend_from_slice(&(data.len() as u64).to_le_bytes());
        payload.extend_from_slice(&file_crc.to_le_bytes());

        conn.send_command(protocol::Cmd::FsWrite, &payload)?;
        match conn.recv_response(std::time::Duration::from_secs(2)) {
            Ok(Some(pkt)) if pkt.cmd == protocol::Cmd::Ok => {}
            Ok(Some(pkt)) if pkt.cmd == protocol::Cmd::Err => {
                return Err(format!("FsWrite error: {}", parse_err_msg(&pkt)).into());
            }
            Ok(None) => {
                return Err(format!("No response to FS_WRITE (device may have rebooted).").into());
            }
            _ => {
                return Err(format!("No response to FS_WRITE.").into());
            }
        }

        // Send chunks
        let chunk_size = protocol::DEFAULT_CHUNK_SIZE;
        let total_chunks = (data.len() + chunk_size - 1) / chunk_size;
        for (seq, chunk) in data.chunks(chunk_size).enumerate() {
            let mut chunk_payload = Vec::with_capacity(4 + chunk.len());
            chunk_payload.extend_from_slice(&(seq as u32).to_le_bytes());
            chunk_payload.extend_from_slice(chunk);

            conn.send_command(protocol::Cmd::FsWriteChunk, &chunk_payload)?;
            // SD flush at 8KiB threshold can take seconds on slow cards
            match conn.recv_response(std::time::Duration::from_secs(15)) {
                Ok(Some(pkt)) if pkt.cmd == protocol::Cmd::Ok => {}
                Ok(Some(pkt)) if pkt.cmd == protocol::Cmd::Err => {
                    return Err(format!("\nChunk {} error: {}", seq, parse_err_msg(&pkt)).into());
                }
                Ok(None) => {
                    return Err(format!("\nChunk {} timed out (device may have rebooted).", seq).into());
                }
                _ => {
                    return Err(format!("\nChunk {} failed.", seq).into());
                }
            }

            let pct = ((seq + 1) as f64 / total_chunks as f64 * 100.0) as u32;
            print!("\r  {}/{} chunks ({}%)", seq + 1, total_chunks, pct);
            std::io::Write::flush(&mut std::io::stdout())?;
        }
        println!();

        // FS_WRITE_DONE
        conn.send_command(protocol::Cmd::FsWriteDone, &file_crc.to_le_bytes())?;
        match conn.recv_response(std::time::Duration::from_secs(15)) {
            Ok(Some(pkt)) if pkt.cmd == protocol::Cmd::Ok => {
                println!("Upload complete.");
            }
            Ok(Some(pkt)) if pkt.cmd == protocol::Cmd::Err => {
                return Err(format!("Verify error: {}", parse_err_msg(&pkt)).into());
            }
            _ => {
                return Err("No final ACK.".into());
            }
        }

        Ok(())
    }

    pub fn pull(port: &str, baud: u32, device: &str, local: Option<&std::path::Path>, no_negotiate: bool) -> Result<(), Box<dyn std::error::Error>> {
        let local_path = match local {
            Some(p) => p.to_path_buf(),
            None => PathBuf::from(std::path::Path::new(device).file_name().unwrap_or_default()),
        };

        let mut conn = connect_protocol(port, baud)?;
        let negotiated = if no_negotiate { baud } else { negotiate_baud(&mut conn, baud) };
        let result = pull_inner(&mut conn, device, &local_path);
        restore_baud(&mut conn, negotiated);
        result
    }

    fn pull_inner(conn: &mut SerialConnection, device: &str, local_path: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
        // Get file size first via FS_STAT
        let path_bytes = device.as_bytes();
        let mut stat_payload = Vec::with_capacity(2 + path_bytes.len());
        stat_payload.extend_from_slice(&(path_bytes.len() as u16).to_le_bytes());
        stat_payload.extend_from_slice(path_bytes);

        conn.send_command(protocol::Cmd::FsStat, &stat_payload)?;
        let file_size = match conn.recv_response(std::time::Duration::from_secs(2)) {
            Ok(Some(pkt)) if pkt.cmd == protocol::Cmd::Data && pkt.payload().len() >= 8 => {
                u64::from_le_bytes(pkt.payload()[..8].try_into().unwrap())
            }
            Ok(Some(pkt)) if pkt.cmd == protocol::Cmd::Err => {
                return Err(format!("Error: {}", parse_err_msg(&pkt)).into());
            }
            _ => {
                return Err(format!("Could not stat file.").into());
            }
        };

        println!("Downloading {} ({} bytes) from {}...", local_path.display(), file_size, device);

        let chunk_size = protocol::DEFAULT_CHUNK_SIZE as u64;
        let mut file_data = Vec::with_capacity(file_size as usize);
        let mut offset = 0u64;

        while offset < file_size {
            let read_len = chunk_size.min(file_size - offset);
            let mut read_payload = Vec::with_capacity(2 + path_bytes.len() + 8 + 4);
            read_payload.extend_from_slice(&(path_bytes.len() as u16).to_le_bytes());
            read_payload.extend_from_slice(path_bytes);
            read_payload.extend_from_slice(&offset.to_le_bytes());
            read_payload.extend_from_slice(&(read_len as u32).to_le_bytes());

            conn.send_command(protocol::Cmd::FsRead, &read_payload)?;
            match conn.recv_response(std::time::Duration::from_secs(3)) {
                Ok(Some(pkt)) if pkt.cmd == protocol::Cmd::Data => {
                    file_data.extend_from_slice(pkt.payload());
                    offset += pkt.payload().len() as u64;
                }
                Ok(Some(pkt)) if pkt.cmd == protocol::Cmd::Err => {
                    return Err(format!("Read error: {}", parse_err_msg(&pkt)).into());
                }
                _ => {
                    return Err(format!("Read failed at offset {}.", offset).into());
                }
            }

            let pct = if file_size > 0 { (offset as f64 / file_size as f64 * 100.0) as u32 } else { 100 };
            print!("\r  {}/{} bytes ({}%)", offset, file_size, pct);
            std::io::Write::flush(&mut std::io::stdout())?;
        }
        println!();

        std::fs::write(&local_path, &file_data)?;
        println!("Saved to {}.", local_path.display());

        Ok(())
    }

    pub fn mv(port: &str, baud: u32, src: &str, dst: &str) -> Result<(), Box<dyn std::error::Error>> {
        let mut conn = connect_protocol(port, baud)?;

        let mut payload = Vec::new();
        let src_bytes = src.as_bytes();
        payload.extend_from_slice(&(src_bytes.len() as u16).to_le_bytes());
        payload.extend_from_slice(src_bytes);
        payload.extend_from_slice(dst.as_bytes());

        conn.send_command(protocol::Cmd::FsRename, &payload)?;
        match conn.recv_response(std::time::Duration::from_secs(2)) {
            Ok(Some(pkt)) if pkt.cmd == protocol::Cmd::Ok => {
                println!("Renamed: {} -> {}", src, dst);
                Ok(())
            }
            Ok(Some(pkt)) if pkt.cmd == protocol::Cmd::Err => {
                Err(format!("Rename error: {}", parse_err_msg(&pkt)).into())
            }
            Ok(None) => {
                Err(format!("No response (device may have rebooted).").into())
            }
            _ => {
                Err(format!("Rename failed.").into())
            }
        }
    }

    pub fn cp(port: &str, baud: u32, src: &str, dst: &str) -> Result<(), Box<dyn std::error::Error>> {
        let mut conn = connect_protocol(port, baud)?;

        let mut payload = Vec::new();
        let src_bytes = src.as_bytes();
        payload.extend_from_slice(&(src_bytes.len() as u16).to_le_bytes());
        payload.extend_from_slice(src_bytes);
        payload.extend_from_slice(dst.as_bytes());

        conn.send_command(protocol::Cmd::FsCopy, &payload)?;
        match conn.recv_response(std::time::Duration::from_secs(5)) {
            Ok(Some(pkt)) if pkt.cmd == protocol::Cmd::Ok => {
                println!("Copied: {} -> {}", src, dst);
                Ok(())
            }
            Ok(Some(pkt)) if pkt.cmd == protocol::Cmd::Err => {
                Err(format!("Copy error: {}", parse_err_msg(&pkt)).into())
            }
            Ok(None) => {
                Err(format!("No response (device may have rebooted).").into())
            }
            _ => {
                Err(format!("Copy failed.").into())
            }
        }
    }

    pub fn edit(port: &str, baud: u32, file: &str) -> Result<(), Box<dyn std::error::Error>> {
        let mut conn = connect_protocol(port, baud)?;

        // Step 1: Pull the file to a temp location
        let temp_path = std::env::temp_dir().join("flashpoint_edit.tmp");

        // Get file size
        let mut stat_payload = Vec::new();
        let file_bytes = file.as_bytes();
        stat_payload.extend_from_slice(&(file_bytes.len() as u16).to_le_bytes());
        stat_payload.extend_from_slice(file_bytes);
        conn.send_command(protocol::Cmd::FsStat, &stat_payload)?;

        let file_size = match conn.recv_response(std::time::Duration::from_secs(2)) {
            Ok(Some(pkt)) if pkt.cmd == protocol::Cmd::Data => {
                let d = pkt.payload();
                if d.len() >= 8 {
                    u64::from_le_bytes(d[..8].try_into().unwrap())
                } else {
                    0
                }
            }
            _ => 0,
        };

        // Read the file
        let mut file_data = Vec::new();
        let mut offset = 0u64;
        let chunk_size = 4096u32;
        while offset < file_size {
            let mut payload = Vec::new();
            payload.extend_from_slice(&(file_bytes.len() as u16).to_le_bytes());
            payload.extend_from_slice(file_bytes);
            payload.extend_from_slice(&offset.to_le_bytes());
            payload.extend_from_slice(&chunk_size.to_le_bytes());
            conn.send_command(protocol::Cmd::FsRead, &payload)?;
            match conn.recv_response(std::time::Duration::from_secs(2)) {
                Ok(Some(pkt)) if pkt.cmd == protocol::Cmd::Data => {
                    file_data.extend_from_slice(pkt.payload());
                    offset += pkt.payload().len() as u64;
                }
                _ => break,
            }
        }

        if file_data.is_empty() {
            println!("New file: {}", file);
        }

        std::fs::write(&temp_path, &file_data)?;

        // Step 2: Open editor
        let editor = std::env::var("EDITOR")
            .or_else(|_| std::env::var("VISUAL"))
            .unwrap_or_else(|_| "vi".to_string());

        println!("Opening {} in {}...", temp_path.display(), editor);
        let status = std::process::Command::new(&editor)
            .arg(temp_path.to_str().unwrap())
            .status()?;
        if !status.success() {
            eprintln!("Editor exited with status: {}", status);
            let _ = std::fs::remove_file(&temp_path);
            return Ok(());
        }

        // Step 3: Push the modified file back
        let modified_data = std::fs::read(&temp_path)?;
        let _ = std::fs::remove_file(&temp_path);

        // Use existing push logic inline
        let total_size = modified_data.len() as u64;
        let file_crc = crc::Crc::<u32>::new(&crc::CRC_32_ISO_HDLC).checksum(&modified_data);

        // FsWrite
        let mut payload = Vec::new();
        payload.extend_from_slice(&(file_bytes.len() as u16).to_le_bytes());
        payload.extend_from_slice(file_bytes);
        payload.extend_from_slice(&total_size.to_le_bytes());
        payload.extend_from_slice(&file_crc.to_le_bytes());
        conn.send_command(protocol::Cmd::FsWrite, &payload)?;
        match conn.recv_response(std::time::Duration::from_secs(2)) {
            Ok(Some(pkt)) if pkt.cmd == protocol::Cmd::Ok => {}
            _ => {
                return Err(format!("FsWrite failed.").into());
            }
        }

        // Chunks
        let chunk_size = 4096;
        let mut offset = 0usize;
        let mut seq = 0u32;
        while offset < modified_data.len() {
            let end = (offset + chunk_size).min(modified_data.len());
            let chunk = &modified_data[offset..end];
            let mut chunk_payload = Vec::new();
            chunk_payload.extend_from_slice(&seq.to_le_bytes());
            chunk_payload.extend_from_slice(chunk);
            conn.send_command(protocol::Cmd::FsWriteChunk, &chunk_payload)?;
            match conn.recv_response(std::time::Duration::from_secs(2)) {
                Ok(Some(pkt)) if pkt.cmd == protocol::Cmd::Ok => {}
                _ => {
                    return Err(format!("Chunk {} failed.", seq).into());
                }
            }
            offset = end;
            seq += 1;
            let pct = if total_size > 0 { (offset as f64 / total_size as f64 * 100.0) as u32 } else { 100 };
            print!("\r  {}/{} bytes ({}%)", offset, total_size, pct);
            std::io::Write::flush(&mut std::io::stdout())?;
        }
        println!();

        // FsWriteDone
        let mut done_payload = Vec::new();
        done_payload.extend_from_slice(&file_crc.to_le_bytes());
        conn.send_command(protocol::Cmd::FsWriteDone, &done_payload)?;
        match conn.recv_response(std::time::Duration::from_secs(2)) {
            Ok(Some(pkt)) if pkt.cmd == protocol::Cmd::Ok => {
                println!("Saved: {}", file);
                Ok(())
            }
            Ok(Some(pkt)) if pkt.cmd == protocol::Cmd::Err => {
                Err(format!("Save error: {}", parse_err_msg(&pkt)).into())
            }
            _ => {
                Err(format!("Save failed.").into())
            }
        }
    }

    pub fn exec(port: &str, baud: u32, file: &str) -> Result<(), Box<dyn std::error::Error>> {
        let mut conn = connect_protocol(port, baud)?;

        let mut payload = Vec::new();
        let file_bytes = file.as_bytes();
        payload.extend_from_slice(&(file_bytes.len() as u16).to_le_bytes());
        payload.extend_from_slice(file_bytes);

        conn.send_command(protocol::Cmd::FsLuaExec, &payload)?;
        match conn.recv_response(std::time::Duration::from_secs(10)) {
            Ok(Some(pkt)) if pkt.cmd == protocol::Cmd::Data => {
                let output = std::str::from_utf8(pkt.payload()).unwrap_or("(binary output)");
                if !output.is_empty() {
                    println!("=> {}", output);
                }
                Ok(())
            }
            Ok(Some(pkt)) if pkt.cmd == protocol::Cmd::Ok => {
                println!("Executed: {}", file);
                Ok(())
            }
            Ok(Some(pkt)) if pkt.cmd == protocol::Cmd::Err => {
                Err(format!("Error: {}", parse_err_msg(&pkt)).into())
            }
            Ok(None) => {
                Err(format!("No response (device may have rebooted).").into())
            }
            _ => {
                Err(format!("Exec failed.").into())
            }
        }
    }

    // ── Helpers ──

    fn parse_err_msg(pkt: &protocol::Packet) -> String {
        let data = pkt.payload();
        if data.len() < 3 {
            return "unknown error".into();
        }
        let msg_len = u16::from_le_bytes([data[1], data[2]]) as usize;
        if data.len() < 3 + msg_len {
            return "unknown error".into();
        }
        String::from_utf8_lossy(&data[3..3 + msg_len]).into_owned()
    }

    fn format_size(size: u64) -> String {
        if size < 1024 {
            format!("{}B", size)
        } else if size < 1024 * 1024 {
            format!("{:.1}K", size as f64 / 1024.0)
        } else if size < 1024 * 1024 * 1024 {
            format!("{:.1}M", size as f64 / (1024.0 * 1024.0))
        } else {
            format!("{:.1}G", size as f64 / (1024.0 * 1024.0 * 1024.0))
        }
    }

    // ── Raw terminal ──

    #[cfg(unix)]
    struct RawTerminal {
        fd: libc::c_int,
        orig: libc::termios,
    }

    #[cfg(unix)]
    impl RawTerminal {
        fn new() -> Result<Self, Box<dyn std::error::Error>> {
            unsafe {
                use std::os::unix::io::AsRawFd;
                let fd = std::io::stdin().as_raw_fd();
                let mut termios: libc::termios = std::mem::zeroed();
                libc::tcgetattr(fd, &mut termios);
                let orig = termios;
                libc::cfmakeraw(&mut termios);
                libc::tcsetattr(fd, libc::TCSANOW, &termios);
                Ok(RawTerminal { fd, orig })
            }
        }
    }

    #[cfg(unix)]
    impl Drop for RawTerminal {
        fn drop(&mut self) {
            unsafe {
                libc::tcsetattr(self.fd, libc::TCSANOW, &self.orig);
            }
        }
    }

    #[cfg(not(unix))]
    struct RawTerminal;

    #[cfg(not(unix))]
    impl RawTerminal {
        fn new() -> Result<Self, Box<dyn std::error::Error>> {
            Ok(RawTerminal)
        }
    }
}

// ── Non-blocking stdin (Unix only) ──

#[cfg(unix)]
fn try_read_byte() -> Option<u8> {
    use std::os::unix::io::AsRawFd;
    let fd = std::io::stdin().as_raw_fd();
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL, 0);
        libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
        let mut buf = [0u8; 1];
        let n = libc::read(fd, buf.as_mut_ptr() as *mut libc::c_void, 1);
        libc::fcntl(fd, libc::F_SETFL, flags);
        if n == 1 {
            Some(buf[0])
        } else {
            None
        }
    }
}

#[cfg(not(unix))]
fn try_read_byte() -> Option<u8> {
    None
}
