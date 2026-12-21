//! Bare-bones text editor (`edit` command).

use common::Platform;

use super::util::{format_u64_into, uart_write};

// ─── Bare-bones text editor ─────────────────────────────────────────────────

/// Escape sequence state machine for the editor.
enum EscState {
    Idle,
    GotEsc,       // saw 0x1B
    GotBracket,   // saw ESC [
    GotO,         // saw ESC O
}

/// Editor state — all on the stack/heap, no globals needed.
struct EditorState {
    lines: std::vec::Vec<std::string::String>,
    cursor_row: usize,
    cursor_col: usize,
    scroll_y: usize,
    modified: bool,
    filename: std::string::String,
    screen_rows: usize, // rows available for content (total - 2 for status/hint)
}

impl EditorState {
    fn new(filename: &str, content: &str) -> Self {
        let lines: std::vec::Vec<std::string::String> = if content.is_empty() {
            std::vec::Vec::from([std::string::String::new()])
        } else {
            content.lines().map(std::string::String::from).collect()
        };
        // Default to 22 rows (24 - 1 status bar - 1 hint bar)
        Self {
            lines,
            cursor_row: 0,
            cursor_col: 0,
            scroll_y: 0,
            modified: false,
            filename: std::string::String::from(filename),
            screen_rows: 22,
        }
    }

    fn total_lines(&self) -> usize {
        self.lines.len()
    }

    fn current_line(&self) -> &str {
        &self.lines[self.cursor_row]
    }

    fn move_cursor(&mut self, dx: i32, dy: i32) {
        let new_row = (self.cursor_row as i32 + dy).max(0) as usize;
        self.cursor_row = new_row.min(self.lines.len().saturating_sub(1));
        let line_len = self.current_line().len();
        let new_col = (self.cursor_col as i32 + dx).max(0) as usize;
        self.cursor_col = new_col.min(line_len);
    }

    fn insert_char(&mut self, ch: char) {
        let line = &mut self.lines[self.cursor_row];
        line.insert(self.cursor_col, ch);
        self.cursor_col += 1;
        self.modified = true;
    }

    fn delete_char_before(&mut self) {
        if self.cursor_col > 0 {
            let line = &mut self.lines[self.cursor_row];
            line.remove(self.cursor_col - 1);
            self.cursor_col -= 1;
            self.modified = true;
        } else if self.cursor_row > 0 {
            // Join with previous line
            let current = self.lines.remove(self.cursor_row);
            self.cursor_row -= 1;
            self.cursor_col = self.lines[self.cursor_row].len();
            self.lines[self.cursor_row].push_str(&current);
            self.modified = true;
        }
    }

    fn insert_newline(&mut self) {
        let line = &mut self.lines[self.cursor_row];
        let rest = line[self.cursor_col..].to_owned();
        line.truncate(self.cursor_col);
        self.cursor_row += 1;
        self.cursor_col = 0;
        self.lines.insert(self.cursor_row, rest);
        self.modified = true;
    }

    fn scroll_into_view(&mut self) {
        if self.cursor_row < self.scroll_y {
            self.scroll_y = self.cursor_row;
        }
        if self.cursor_row >= self.scroll_y + self.screen_rows {
            self.scroll_y = self.cursor_row - self.screen_rows + 1;
        }
    }

    fn draw(&self, platform: &dyn Platform) {
        // Clear screen and move to top
        uart_write(platform, b"\x1b[2J\x1b[H");

        // Status bar (row 1, inverse video)
        uart_write(platform, b"\x1b[1;1H\x1b[7m ");
        uart_write(platform, self.filename.as_bytes());
        if self.modified {
            uart_write(platform, b" [+]");
        }
        uart_write(platform, b"  ");
        // Row:Col / Total
        let mut buf = [0u8; 40];
        let pos = write_status(&mut buf, self.cursor_row + 1, self.cursor_col + 1, self.total_lines());
        uart_write(platform, &buf[..pos]);
        // Pad to end of line
        uart_write(platform, b"\x1b[0m\x1b[2K");

        // Content rows
        for i in 0..self.screen_rows {
            let line_idx = self.scroll_y + i;
            // Position cursor
            uart_write(platform, b"\x1b[");
            let row_str = format!("{}", i + 2); // +2 because row 1 is status bar
            uart_write(platform, row_str.as_bytes());
            uart_write(platform, b";1H\x1b[2K");
            if line_idx < self.lines.len() {
                uart_write(platform, self.lines[line_idx].as_bytes());
            }
        }

        // Hint bar at bottom
        let hint_row = self.screen_rows + 2;
        uart_write(platform, b"\x1b[");
        let hint_str = format!("{}", hint_row);
        uart_write(platform, hint_str.as_bytes());
        uart_write(platform, b";1H\x1b[2K\x1b[7m ^S save  ^X exit \x1b[0m");

        // Position actual cursor
        let vis_row = self.cursor_row - self.scroll_y + 2; // +2: status bar is row 1
        let vis_col = self.cursor_col + 1;
        uart_write(platform, b"\x1b[");
        let r = format!("{}", vis_row);
        let c = format!("{}", vis_col);
        uart_write(platform, r.as_bytes());
        uart_write(platform, b";");
        uart_write(platform, c.as_bytes());
        uart_write(platform, b"H");
    }
}

/// Write "row:col / total" into buf, return bytes written.
fn write_status(buf: &mut [u8], row: usize, col: usize, total: usize) -> usize {
    let mut pos = 0;
    let r = format_u64_into(buf, row as u64);
    let rlen = r.len();
    pos += rlen;
    buf[pos] = b':';
    pos += 1;
    let c = format_u64_into(&mut buf[pos..], col as u64);
    pos += c.len();
    buf[pos] = b' ';
    pos += 1;
    buf[pos] = b'/';
    pos += 1;
    buf[pos] = b' ';
    pos += 1;
    let t = format_u64_into(&mut buf[pos..], total as u64);
    pos += t.len();
    pos
}

pub(super) fn cmd_edit(platform: &dyn Platform, args: &str) {
    let filename = args.trim();
    if filename.is_empty() {
        uart_write(platform, b"Usage: edit <file>\r\n");
        return;
    }

    // Read file content
    let content = match crate::fs::mount(platform) {
        Ok(mut fs) => {
            match fs.open(filename) {
                Ok(mut file) => {
                    let size = file.size();
                    if size > 256 * 1024 {
                        uart_write(platform, b"Error: file too large (max 256KB)\r\n");
                        return;
                    }
                    let mut buf = std::vec::Vec::with_capacity(size as usize);
                    let mut tmp = [0u8; 4096];
                    loop {
                        match file.read(&mut tmp) {
                            Ok(0) => break,
                            Ok(n) => buf.extend_from_slice(&tmp[..n]),
                            Err(_) => break,
                        }
                    }
                    std::string::String::from_utf8(buf).unwrap_or_else(|_| std::string::String::from("(binary file)"))
                }
                Err(_) => std::string::String::new(), // New file
            }
        }
        Err(e) => {
            uart_write(platform, b"No SD card: ");
            let msg = format!("{:?}", e);
            uart_write(platform, msg.as_bytes());
            uart_write(platform, b"\r\n");
            return;
        }
    };

    let mut state = EditorState::new(filename, &content);
    state.draw(platform);

    let mut esc_state = EscState::Idle;

    loop {
        let byte = match platform.uart_poll_byte() {
            Some(b) => b,
            None => {
                platform.sleep_ms(1);
                continue;
            }
        };

        match esc_state {
            EscState::Idle => {
                match byte {
                    // Ctrl+S — save
                    0x13 => {
                        save_file(platform, &state);
                        state.modified = false;
                        state.draw(platform);
                    }
                    // Ctrl+X — exit
                    0x18 => {
                        if state.modified {
                            uart_write(platform, b"\x1b[2J\x1b[H");
                            uart_write(platform, b"Unsaved changes! Ctrl+S to save, Ctrl+X again to quit.\r\n");
                            // Wait for next Ctrl+X or other input
                            loop {
                                match platform.uart_poll_byte() {
                                    Some(0x18) => {
                                        uart_write(platform, b"\x1b[2J\x1b[H");
                                        return;
                                    }
                                    Some(_) => {
                                        state.draw(platform);
                                        break;
                                    }
                                    None => platform.sleep_ms(1),
                                }
                            }
                        } else {
                            uart_write(platform, b"\x1b[2J\x1b[H");
                            return;
                        }
                    }
                    // ESC — start escape sequence
                    0x1B => esc_state = EscState::GotEsc,
                    // Enter — insert newline
                    b'\r' | b'\n' => {
                        state.insert_newline();
                        state.scroll_into_view();
                        state.draw(platform);
                    }
                    // Backspace / DEL
                    0x7F | 0x08 => {
                        state.delete_char_before();
                        state.scroll_into_view();
                        state.draw(platform);
                    }
                    // Tab — insert 4 spaces
                    b'\t' => {
                        for _ in 0..4 {
                            state.insert_char(' ');
                        }
                        state.draw(platform);
                    }
                    // Printable ASCII
                    0x20..=0x7E => {
                        state.insert_char(byte as char);
                        state.draw(platform);
                    }
                    _ => {}
                }
            }
            EscState::GotEsc => {
                match byte {
                    b'[' => esc_state = EscState::GotBracket,
                    b'O' => esc_state = EscState::GotO,
                    _ => esc_state = EscState::Idle,
                }
            }
            EscState::GotBracket => {
                esc_state = EscState::Idle;
                match byte {
                    b'A' => { state.move_cursor(0, -1); state.scroll_into_view(); state.draw(platform); }
                    b'B' => { state.move_cursor(0, 1); state.scroll_into_view(); state.draw(platform); }
                    b'C' => { state.move_cursor(1, 0); state.draw(platform); }
                    b'D' => { state.move_cursor(-1, 0); state.draw(platform); }
                    b'H' => { state.cursor_col = 0; state.draw(platform); }
                    b'F' => { state.cursor_col = state.current_line().len(); state.draw(platform); }
                    b'~' => {} // Some sequences end with ~, already handled below
                    b'1' => {
                        // Could be Home (ESC[1~) or CSI sequence — wait for ~ or next byte
                        // For simplicity, treat as Home
                        state.cursor_col = 0;
                        state.draw(platform);
                    }
                    b'3' => {
                        // Delete key (ESC[3~) — delete char at cursor
                        if state.cursor_col < state.current_line().len() {
                            let line = &mut state.lines[state.cursor_row];
                            line.remove(state.cursor_col);
                            state.modified = true;
                            state.draw(platform);
                        }
                    }
                    b'4' => { state.cursor_col = state.current_line().len(); state.draw(platform); } // End
                    b'5' => { // Page up
                        state.move_cursor(0, -(state.screen_rows as i32));
                        state.scroll_into_view();
                        state.draw(platform);
                    }
                    b'6' => { // Page down
                        state.move_cursor(0, state.screen_rows as i32);
                        state.scroll_into_view();
                        state.draw(platform);
                    }
                    _ => {}
                }
            }
            EscState::GotO => {
                esc_state = EscState::Idle;
                match byte {
                    b'A' => { state.move_cursor(0, -1); state.scroll_into_view(); state.draw(platform); }
                    b'B' => { state.move_cursor(0, 1); state.scroll_into_view(); state.draw(platform); }
                    b'C' => { state.move_cursor(1, 0); state.draw(platform); }
                    b'D' => { state.move_cursor(-1, 0); state.draw(platform); }
                    b'H' => { state.cursor_col = 0; state.draw(platform); }
                    b'F' => { state.cursor_col = state.current_line().len(); state.draw(platform); }
                    _ => {}
                }
            }
        }
    }
}

fn save_file(platform: &dyn Platform, state: &EditorState) {
    let mut data = std::vec::Vec::new();
    for (i, line) in state.lines.iter().enumerate() {
        data.extend_from_slice(line.as_bytes());
        if i < state.lines.len() - 1 {
            data.push(b'\n');
        }
    }
    match crate::fs::mount(platform) {
        Ok(mut fs) => match fs.write_file(&state.filename, &data) {
            Ok(()) => {
                uart_write(platform, b"\x1b[1;1H\x1b[7m Saved: ");
                uart_write(platform, state.filename.as_bytes());
                uart_write(platform, b" \x1b[0m");
            }
            Err(e) => {
                uart_write(platform, b"\x1b[1;1H\x1b[7m Save error! \x1b[0m");
                let msg = format!("{:?}", e);
                uart_write(platform, msg.as_bytes());
            }
        },
        Err(_) => {
            uart_write(platform, b"\x1b[1;1H\x1b[7m No SD card! \x1b[0m");
        }
    }
}
