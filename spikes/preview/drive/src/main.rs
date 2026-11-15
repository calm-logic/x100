//! Drives the X display like a user, through XTEST, and captures it. Coordinates are root pixels.
//!
//! drive click X Y | rclick X Y | type TEXT | key KEYSYM_HEX | scroll X Y N (negative: up) | drag X1 Y1 X2 Y2 STEPS MS
//!       | shot X Y W H OUT.png | origin XID | stack

use std::{thread::sleep, time::Duration};

use x11rb::{
    connection::Connection,
    protocol::{
        xproto::{ConnectionExt, ImageFormat, Window},
        xtest::ConnectionExt as _,
    },
    rust_connection::RustConnection,
};

const MOTION: u8 = 6;
const PRESS: u8 = 4;
const RELEASE: u8 = 5;
const KEY_PRESS: u8 = 2;
const KEY_RELEASE: u8 = 3;

struct X {
    conn: RustConnection,
    root: Window,
}

impl X {
    fn fake(&self, kind: u8, detail: u8, x: i16, y: i16) {
        self.conn
            .xtest_fake_input(kind, detail, 0, self.root, x, y, 0)
            .unwrap();
        self.conn.flush().unwrap();
        // Xwayland queues a fake event and processes it on a later pass of its loop. Without
        // these round trips the last event of a click (the release) waits for the next input.
        for _ in 0..2 {
            sleep(Duration::from_millis(10));
            self.conn.get_input_focus().unwrap().reply().unwrap();
        }
    }
    fn motion(&self, x: i16, y: i16) {
        self.fake(MOTION, 0, x, y);
    }
    fn button(&self, b: u8) {
        self.fake(PRESS, b, 0, 0);
        sleep(Duration::from_millis(30));
        self.fake(RELEASE, b, 0, 0);
    }
    fn keycode_for(&self, keysym: u32) -> u8 {
        let setup = self.conn.setup();
        let (min, max) = (setup.min_keycode, setup.max_keycode);
        let map = self
            .conn
            .get_keyboard_mapping(min, max - min + 1)
            .unwrap()
            .reply()
            .unwrap();
        let per = map.keysyms_per_keycode as usize;
        for (i, syms) in map.keysyms.chunks(per).enumerate() {
            if syms.first() == Some(&keysym) {
                return min + i as u8;
            }
        }
        panic!("no keycode for keysym 0x{keysym:x}");
    }
    fn key(&self, keysym: u32) {
        let code = self.keycode_for(keysym);
        self.fake(KEY_PRESS, code, 0, 0);
        sleep(Duration::from_millis(20));
        self.fake(KEY_RELEASE, code, 0, 0);
        sleep(Duration::from_millis(20));
    }
}

fn n<T: std::str::FromStr>(s: &str) -> T
where
    T::Err: std::fmt::Debug,
{
    s.parse().unwrap()
}

fn main() {
    let (conn, screen) = x11rb::connect(None).unwrap();
    let root = conn.setup().roots[screen].root;
    let x = X { conn, root };
    let args: Vec<String> = std::env::args().skip(1).collect();
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    match a.as_slice() {
        ["click", px, py] => {
            x.motion(n(px), n(py));
            sleep(Duration::from_millis(50));
            x.button(1);
        }
        ["rclick", px, py] => {
            x.motion(n(px), n(py));
            sleep(Duration::from_millis(50));
            x.button(3);
        }
        ["type", text] => {
            for c in text.chars() {
                // Lowercase ASCII letters, digits and space share their keysym with their code point.
                x.key(c as u32);
            }
        }
        ["key", hex] => x.key(u32::from_str_radix(hex.trim_start_matches("0x"), 16).unwrap()),
        ["scroll", px, py, count] => {
            x.motion(n(px), n(py));
            sleep(Duration::from_millis(50));
            let count: i32 = n(count);
            for _ in 0..count.abs() {
                x.button(if count < 0 { 4 } else { 5 });
                sleep(Duration::from_millis(30));
            }
        }
        ["drag", x1, y1, x2, y2, steps, ms] => {
            let (x1, y1, x2, y2): (f32, f32, f32, f32) = (n(x1), n(y1), n(x2), n(y2));
            let steps: u32 = n(steps);
            x.motion(x1 as i16, y1 as i16);
            sleep(Duration::from_millis(100));
            x.fake(PRESS, 1, 0, 0);
            for i in 1..=steps {
                let t = i as f32 / steps as f32;
                x.motion((x1 + (x2 - x1) * t) as i16, (y1 + (y2 - y1) * t) as i16);
                sleep(Duration::from_millis(n(ms)));
            }
            x.fake(RELEASE, 1, 0, 0);
        }
        // Xwayland is rootless under WSLg, so GetImage on the root fails with BadMatch. A window's
        // own image includes its children, which is what the reparented web view needs.
        ["shot", xid, out] => {
            let xid = u32::from_str_radix(xid.trim_start_matches("0x"), 16).unwrap();
            let g = x.conn.get_geometry(xid).unwrap().reply().unwrap();
            let (w, h) = (g.width, g.height);
            let img = x
                .conn
                .get_image(ImageFormat::Z_PIXMAP, xid, 0, 0, w, h, !0)
                .unwrap()
                .reply()
                .unwrap();
            let mut rgb = Vec::with_capacity(w as usize * h as usize * 3);
            for px in img.data.chunks(4) {
                rgb.extend_from_slice(&[px[2], px[1], px[0]]);
            }
            let file = std::fs::File::create(out).unwrap();
            let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w as u32, h as u32);
            enc.set_color(png::ColorType::Rgb);
            enc.write_header().unwrap().write_image_data(&rgb).unwrap();
        }
        // Grabs the window's image N times back to back and counts, in each, the pixels of the
        // panel's red (0x8b0000) inside the panel's rectangle: red means the web view lags it.
        ["burst", xid, count] => {
            let xid = u32::from_str_radix(xid.trim_start_matches("0x"), 16).unwrap();
            let start = std::time::Instant::now();
            for _ in 0..n::<u32>(count) {
                let g = x.conn.get_geometry(xid).unwrap().reply().unwrap();
                let Ok(Ok(img)) = x
                    .conn
                    .get_image(ImageFormat::Z_PIXMAP, xid, 0, 0, g.width, g.height, !0)
                    .map(|c| c.reply())
                else {
                    continue;
                };
                let (w, h) = (g.width as usize, g.height as usize);
                let mut red = 0;
                for yy in 48..h.saturating_sub(8) {
                    for xx in 188..w.saturating_sub(8) {
                        let i = (yy * w + xx) * 4;
                        let (b, gg, r) = (img.data[i], img.data[i + 1], img.data[i + 2]);
                        if r.abs_diff(139) < 6 && gg < 6 && b < 6 {
                            red += 1;
                        }
                    }
                }
                println!("{} {w}x{h} red={red}", start.elapsed().as_millis());
            }
        }
        ["pointer", px, py] => {
            x.motion(n(px), n(py));
            sleep(Duration::from_millis(100));
            let p = x.conn.query_pointer(root).unwrap().reply().unwrap();
            println!("pointer {} {} child 0x{:x}", p.root_x, p.root_y, p.child);
        }
        ["origin", xid] => {
            let xid = u32::from_str_radix(xid.trim_start_matches("0x"), 16).unwrap();
            let t = x
                .conn
                .translate_coordinates(xid, root, 0, 0)
                .unwrap()
                .reply()
                .unwrap();
            let g = x.conn.get_geometry(xid).unwrap().reply().unwrap();
            println!("{} {} {} {}", t.dst_x, t.dst_y, g.width, g.height);
        }
        _ => panic!("usage: see the doc comment"),
    }
    x.conn.flush().unwrap();
}
