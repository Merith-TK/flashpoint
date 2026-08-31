/// Flashpoint device management CLI.
///
/// Communicates with the device over UART using the Flashpoint protocol.
/// Provides: console, reboot, lua REPL, list/push/pull file transfer.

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

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Open interactive serial console (raw passthrough, Ctrl+Q to exit)
    Console,

    /// Reboot the device
    Reboot {
        /// Reboot into recovery mode
        #[arg(long)]
        recovery: bool,
    },

    /// Open interactive Lua REPL
    Lua,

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
        Command::Lua => commands::lua(&port_name, baud),
        Command::List { path } => commands::list(&port_name, baud, path),
        Command::Push { local, device } => commands::push(&port_name, baud, &local, device.as_deref()),
        Command::Pull { device, local } => commands::pull(&port_name, baud, &device, local.as_deref()),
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

    pub fn console(port: &str, baud: u32) -> Result<(), Box<dyn std::error::Error>> {
        let mut conn = SerialConnection::open(port, baud)?;
        println!("Connecting to device...");
        conn.wait_for_banner(std::time::Duration::from_secs(3))?;
        println!("Connected. Press Ctrl+Q to exit.\n");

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
                        eprintln!("\nWrite error: {}", e);
                        return Ok(());
                    }
                    ctrl_q_pending = false;
                } else if byte == 0x11 {
                    // Ctrl+Q — start of exit sequence
                    ctrl_q_pending = true;
                } else {
                    if let Err(e) = conn.write_all(&[byte]) {
                        eprintln!("\nWrite error: {}", e);
                        return Ok(());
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

    pub fn lua(port: &str, baud: u32) -> Result<(), Box<dyn std::error::Error>> {
        let mut conn = connect_protocol(port, baud)?;

        // Ping Lua runtime
        conn.send_command(protocol::Cmd::LuaPing, &[])?;
        match conn.recv_response(std::time::Duration::from_secs(2)) {
            Ok(Some(pkt)) if pkt.cmd == protocol::Cmd::Ok => {
                println!("Lua runtime connected.");
            }
            Ok(Some(pkt)) if pkt.cmd == protocol::Cmd::Err => {
                let msg = parse_err_msg(&pkt);
                eprintln!("Lua init error: {}", msg);
                return Ok(());
            }
            _ => {
                eprintln!("No response from device Lua runtime.");
                return Ok(());
            }
        }

        println!("Lua REPL — type code to evaluate, :exit to quit.\n");
        let stdin = std::io::stdin();
        let mut line = String::new();

        loop {
            print!("lua> ");
            std::io::Write::flush(&mut std::io::stdout())?;
            line.clear();
            if stdin.read_line(&mut line)? == 0 {
                break;
            }

            let code = line.trim();
            if code == ":exit" || code == ":quit" {
                break;
            }
            if code.is_empty() {
                continue;
            }

            conn.send_command(protocol::Cmd::LuaEval, code.as_bytes())?;
            match conn.recv_response(std::time::Duration::from_secs(5)) {
                Ok(Some(pkt)) if pkt.cmd == protocol::Cmd::Data => {
                    let result = String::from_utf8_lossy(pkt.payload());
                    if !result.is_empty() {
                        println!("=> {}", result);
                    }
                }
                Ok(Some(pkt)) if pkt.cmd == protocol::Cmd::Err => {
                    let msg = parse_err_msg(&pkt);
                    eprintln!("Error: {}", msg);
                }
                Ok(_) => {
                    eprintln!("Unexpected response.");
                }
                Err(e) => {
                    eprintln!("Communication error: {}", e);
                    break;
                }
            }
        }

        println!("Goodbye.");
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
                eprintln!("Error: {}", parse_err_msg(&pkt));
            }
            _ => {
                eprintln!("No response from device.");
            }
        }

        Ok(())
    }

    pub fn push(port: &str, baud: u32, local: &PathBuf, device: Option<&str>) -> Result<(), Box<dyn std::error::Error>> {
        let data = std::fs::read(local)?;
        let device_path = device.unwrap_or_else(|| local.file_name().unwrap().to_str().unwrap());

        println!("Uploading {} ({} bytes) to {}...", local.display(), data.len(), device_path);

        let mut conn = connect_protocol(port, baud)?;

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
                eprintln!("Error: {}", parse_err_msg(&pkt));
                return Ok(());
            }
            _ => {
                eprintln!("No response to FS_WRITE.");
                return Ok(());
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
            match conn.recv_response(std::time::Duration::from_secs(2)) {
                Ok(Some(pkt)) if pkt.cmd == protocol::Cmd::Ok => {}
                _ => {
                    eprintln!("\nChunk {} failed.", seq);
                    return Ok(());
                }
            }

            let pct = ((seq + 1) as f64 / total_chunks as f64 * 100.0) as u32;
            print!("\r  {}/{} chunks ({}%)", seq + 1, total_chunks, pct);
            std::io::Write::flush(&mut std::io::stdout())?;
        }
        println!();

        // FS_WRITE_DONE
        conn.send_command(protocol::Cmd::FsWriteDone, &file_crc.to_le_bytes())?;
        match conn.recv_response(std::time::Duration::from_secs(2)) {
            Ok(Some(pkt)) if pkt.cmd == protocol::Cmd::Ok => {
                println!("Upload complete.");
            }
            Ok(Some(pkt)) if pkt.cmd == protocol::Cmd::Err => {
                eprintln!("Verify error: {}", parse_err_msg(&pkt));
            }
            _ => {
                eprintln!("No final ACK.");
            }
        }

        Ok(())
    }

    pub fn pull(port: &str, baud: u32, device: &str, local: Option<&std::path::Path>) -> Result<(), Box<dyn std::error::Error>> {
        let local_path = match local {
            Some(p) => p.to_path_buf(),
            None => PathBuf::from(std::path::Path::new(device).file_name().unwrap_or_default()),
        };

        let mut conn = connect_protocol(port, baud)?;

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
                eprintln!("Error: {}", parse_err_msg(&pkt));
                return Ok(());
            }
            _ => {
                eprintln!("Could not stat file.");
                return Ok(());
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
                    eprintln!("Read error: {}", parse_err_msg(&pkt));
                    return Ok(());
                }
                _ => {
                    eprintln!("Read failed at offset {}.", offset);
                    return Ok(());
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
    use std::io::Read;
    use std::os::unix::io::AsRawFd;
    let mut buf = [0u8; 1];
    let stdin = std::io::stdin();
    let fd = stdin.as_raw_fd();
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL, 0);
        libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
        let mut stdin_lock = stdin.lock();
        let result = stdin_lock.read(&mut buf).ok().filter(|&n| n == 1).map(|_| buf[0]);
        libc::fcntl(fd, libc::F_SETFL, flags);
        result
    }
}

#[cfg(not(unix))]
fn try_read_byte() -> Option<u8> {
    None
}
