use crate::io::Platform;
use crate::types::FrameBuffer;

// Single shared row buffer — all rendering happens on one task, never re-entrant.
// Keeping this in .bss instead of on the stack prevents stack overflows in deeply
// nested render calls (e.g. draw_menu → run_item → cal_render → display_flush).
static mut ROW_BUF: [u8; 640] = [0u8; 640];

/// Borrow the shared row buffer.
///
/// # Safety
/// Must only be called from the single rendering task (recovery / boot UI).
/// Never call this from an ISR or across tasks.
#[inline(always)]
pub(crate) unsafe fn row_buf() -> &'static mut [u8; 640] {
    // SAFETY: single-task rendering; no other references are live during a frame.
    unsafe { &mut *core::ptr::addr_of_mut!(ROW_BUF) }
}

fn font_glyph(c: u8) -> [u8; 8] {
    match c.to_ascii_uppercase() {
        b' ' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
        b'!' => [0x18, 0x18, 0x18, 0x18, 0x18, 0x00, 0x18, 0x00],
        b'.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x18, 0x18, 0x00],
        b'-' => [0x00, 0x00, 0x00, 0x7E, 0x00, 0x00, 0x00, 0x00],
        b':' => [0x00, 0x18, 0x18, 0x00, 0x18, 0x18, 0x00, 0x00],
        b'/' => [0x00, 0x02, 0x04, 0x08, 0x10, 0x20, 0x00, 0x00],
        b'0' => [0x3C, 0x42, 0x46, 0x4A, 0x52, 0x62, 0x3C, 0x00],
        b'1' => [0x08, 0x18, 0x08, 0x08, 0x08, 0x08, 0x1C, 0x00],
        b'2' => [0x3C, 0x42, 0x02, 0x0C, 0x30, 0x40, 0x7E, 0x00],
        b'3' => [0x3C, 0x42, 0x02, 0x1C, 0x02, 0x42, 0x3C, 0x00],
        b'4' => [0x04, 0x0C, 0x14, 0x24, 0x7E, 0x04, 0x04, 0x00],
        b'5' => [0x7E, 0x40, 0x7C, 0x02, 0x02, 0x42, 0x3C, 0x00],
        b'6' => [0x3C, 0x40, 0x7C, 0x42, 0x42, 0x42, 0x3C, 0x00],
        b'7' => [0x7E, 0x02, 0x04, 0x08, 0x10, 0x20, 0x20, 0x00],
        b'8' => [0x3C, 0x42, 0x42, 0x3C, 0x42, 0x42, 0x3C, 0x00],
        b'9' => [0x3C, 0x42, 0x42, 0x3E, 0x02, 0x42, 0x3C, 0x00],
        b'A' => [0x18, 0x24, 0x42, 0x7E, 0x42, 0x42, 0x42, 0x00],
        b'B' => [0x7C, 0x42, 0x42, 0x7C, 0x42, 0x42, 0x7C, 0x00],
        b'C' => [0x3C, 0x42, 0x40, 0x40, 0x40, 0x42, 0x3C, 0x00],
        b'D' => [0x78, 0x44, 0x42, 0x42, 0x42, 0x44, 0x78, 0x00],
        b'E' => [0x7E, 0x40, 0x40, 0x7C, 0x40, 0x40, 0x7E, 0x00],
        b'F' => [0x7E, 0x40, 0x40, 0x7C, 0x40, 0x40, 0x40, 0x00],
        b'G' => [0x3C, 0x42, 0x40, 0x4E, 0x42, 0x42, 0x3C, 0x00],
        b'H' => [0x42, 0x42, 0x42, 0x7E, 0x42, 0x42, 0x42, 0x00],
        b'I' => [0x3E, 0x08, 0x08, 0x08, 0x08, 0x08, 0x3E, 0x00],
        b'J' => [0x1E, 0x04, 0x04, 0x04, 0x44, 0x44, 0x3C, 0x00],
        b'K' => [0x42, 0x44, 0x48, 0x70, 0x48, 0x44, 0x42, 0x00],
        b'L' => [0x40, 0x40, 0x40, 0x40, 0x40, 0x40, 0x7E, 0x00],
        b'M' => [0x42, 0x66, 0x5A, 0x42, 0x42, 0x42, 0x42, 0x00],
        b'N' => [0x42, 0x62, 0x52, 0x4A, 0x46, 0x42, 0x42, 0x00],
        b'O' => [0x3C, 0x42, 0x42, 0x42, 0x42, 0x42, 0x3C, 0x00],
        b'P' => [0x7C, 0x42, 0x42, 0x7C, 0x40, 0x40, 0x40, 0x00],
        b'Q' => [0x3C, 0x42, 0x42, 0x42, 0x4A, 0x44, 0x3A, 0x00],
        b'R' => [0x7C, 0x42, 0x42, 0x7C, 0x48, 0x44, 0x42, 0x00],
        b'S' => [0x3C, 0x42, 0x40, 0x3C, 0x02, 0x42, 0x3C, 0x00],
        b'T' => [0x7E, 0x08, 0x08, 0x08, 0x08, 0x08, 0x08, 0x00],
        b'U' => [0x42, 0x42, 0x42, 0x42, 0x42, 0x42, 0x3C, 0x00],
        b'V' => [0x42, 0x42, 0x42, 0x42, 0x24, 0x24, 0x18, 0x00],
        b'W' => [0x42, 0x42, 0x42, 0x42, 0x5A, 0x66, 0x42, 0x00],
        b'X' => [0x42, 0x42, 0x24, 0x18, 0x24, 0x42, 0x42, 0x00],
        b'Y' => [0x42, 0x42, 0x24, 0x18, 0x08, 0x08, 0x08, 0x00],
        b'Z' => [0x7E, 0x02, 0x04, 0x08, 0x10, 0x20, 0x7E, 0x00],
        _ => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
    }
}

pub fn draw_text_row(row: &mut [u8], x_start: usize, text: &str, char_row: u8, fg: u16, bg: u16) {
    let fg_b = fg.to_le_bytes();
    let bg_b = bg.to_le_bytes();
    let row_px = row.len() / 2;
    for (ci, c) in text.bytes().enumerate() {
        let glyph_row = font_glyph(c)[char_row as usize];
        for bit in 0..8usize {
            let logical_x = x_start + ci * 8 + bit;
            let px = (row_px.saturating_sub(1 + logical_x)) * 2;
            if px + 1 >= row.len() {
                continue;
            }
            let color = if (glyph_row >> (7 - bit)) & 1 != 0 {
                fg_b
            } else {
                bg_b
            };
            row[px] = color[0];
            row[px + 1] = color[1];
        }
    }
}

pub fn text_x_center(w: u16, text: &str) -> usize {
    let tw = text.len() * 8;
    if tw >= w as usize {
        0
    } else {
        (w as usize - tw) / 2
    }
}

pub fn display_fill(platform: &dyn Platform, color: u16) {
    let w = platform.display_width();
    let h = platform.display_height();
    let row = unsafe { row_buf() };
    let b = color.to_le_bytes();
    for i in (0..w as usize * 2).step_by(2) {
        row[i] = b[0];
        row[i + 1] = b[1];
    }
    for y in 0..h {
        platform
            .display_flush(&FrameBuffer {
                y,
                data: &row[..w as usize * 2],
            })
            .ok();
    }
}

pub fn display_text(platform: &dyn Platform, x: u16, y: u16, text: &str, fg: u16, bg: u16) {
    let w = platform.display_width();
    let row = unsafe { row_buf() };
    let bg_b = bg.to_le_bytes();
    for row_i in 0u16..8 {
        for i in (0..w as usize * 2).step_by(2) {
            row[i] = bg_b[0];
            row[i + 1] = bg_b[1];
        }
        draw_text_row(
            &mut row[..w as usize * 2],
            x as usize,
            text,
            row_i as u8,
            fg,
            bg,
        );
        platform
            .display_flush(&FrameBuffer {
                y: y + row_i,
                data: &row[..w as usize * 2],
            })
            .ok();
    }
}

/// Draw a filled rectangle at `(x, y)` with size `(w, h)` in the given color.
///
/// Clipped to display bounds. Uses the shared row buffer — single-task safe.
pub fn display_rect(platform: &dyn Platform, x: u16, y: u16, w: u16, h: u16, color: u16) {
    let disp_w = platform.display_width();
    let disp_h = platform.display_height();
    let row = unsafe { row_buf() };
    let c = color.to_le_bytes();

    // Pre-fill one display-width row with the color.
    let fill_w = (w as usize).min(disp_w as usize - x as usize);
    let row_start = x as usize * 2;
    for i in 0..fill_w {
        let px = row_start + i * 2;
        if px + 1 < row.len() {
            row[px] = c[0];
            row[px + 1] = c[1];
        }
    }

    let draw_w = disp_w as usize * 2;
    for row_y in y..(y + h).min(disp_h) {
        // Fill the full display row with 0 (black) outside the rect, color inside.
        // We pre-filled color at row_start; now blank the rest.
        for i in (0..draw_w).step_by(2) {
            if i < row_start || i >= row_start + fill_w * 2 {
                row[i] = 0;
                row[i + 1] = 0;
            }
        }
        platform
            .display_flush(&FrameBuffer {
                y: row_y,
                data: &row[..draw_w],
            })
            .ok();
    }
}

/// Draw a single pixel at `(x, y)` in the given color.
pub fn display_pixel(platform: &dyn Platform, x: u16, y: u16, color: u16) {
    let disp_w = platform.display_width();
    let disp_h = platform.display_height();
    if x >= disp_w || y >= disp_h {
        return;
    }
    let row = unsafe { row_buf() };
    let draw_w = disp_w as usize * 2;
    // Clear the row
    for i in (0..draw_w).step_by(2) {
        row[i] = 0;
        row[i + 1] = 0;
    }
    // Set the single pixel
    let px = x as usize * 2;
    let c = color.to_le_bytes();
    row[px] = c[0];
    row[px + 1] = c[1];
    platform
        .display_flush(&FrameBuffer {
            y,
            data: &row[..draw_w],
        })
        .ok();
}
