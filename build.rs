use std::env;
use std::fs;
use std::path::PathBuf;

/// Generate a crisp 64x64 32-bit BGRA BMP-based Windows ICO procedurally and embed it in the PE.
fn main() {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let ico_path = out_dir.join("app.ico");
    let ico_bytes = generate_ico_64();
    fs::write(&ico_path, ico_bytes).expect("write app.ico");

    let mut res = winresource::WindowsResource::new();
    res.set_icon(ico_path.to_str().unwrap());
    res.set("ProductName", "Antigravity Unblock");
    res.set("FileDescription", "Разблокировка входа в Google Antigravity");
    res.compile().expect("compile Windows resources");
}

fn generate_ico_64() -> Vec<u8> {
    let size: u32 = 64;
    let dib_header_size: u32 = 40;
    let pixel_bytes: u32 = size * size * 4;
    let mask_row_bytes: u32 = ((size + 31) / 32) * 4;
    let mask_bytes: u32 = mask_row_bytes * size;
    let image_size: u32 = dib_header_size + pixel_bytes + mask_bytes;

    let mut out = Vec::with_capacity((6 + 16 + image_size) as usize);
    // ICONDIR
    out.extend_from_slice(&0u16.to_le_bytes()); // reserved
    out.extend_from_slice(&1u16.to_le_bytes()); // type = ICO
    out.extend_from_slice(&1u16.to_le_bytes()); // count = 1

    // ICONDIRENTRY
    out.push(size as u8);
    out.push(size as u8);
    out.push(0); // colors
    out.push(0); // reserved
    out.extend_from_slice(&1u16.to_le_bytes()); // planes
    out.extend_from_slice(&32u16.to_le_bytes()); // bitcount
    out.extend_from_slice(&image_size.to_le_bytes());
    out.extend_from_slice(&22u32.to_le_bytes()); // offset = 6 + 16

    // BITMAPINFOHEADER (height = 2 * size for XOR + AND mask)
    out.extend_from_slice(&dib_header_size.to_le_bytes());
    out.extend_from_slice(&(size as i32).to_le_bytes());
    out.extend_from_slice(&((size * 2) as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    out.extend_from_slice(&(pixel_bytes + mask_bytes).to_le_bytes());
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());

    // Bottom-up BGRA pixels
    for y_rev in (0..size).rev() {
        for x in 0..size {
            let fx = (x as f32 + 0.5) / size as f32 * 2.0 - 1.0;
            let fy = (y_rev as f32 + 0.5) / size as f32 * 2.0 - 1.0;
            let d = (fx.abs().powf(4.2) + fy.abs().powf(4.2)).powf(1.0 / 4.2);
            if d <= 0.94 {
                let alpha = ((0.94 - d) * 28.0).clamp(0.0, 1.0);
                let t = ((fx + fy) * 0.25 + 0.5).clamp(0.0, 1.0);
                let mut r = 79.0 + (124.0 - 79.0) * t;
                let mut g = 86.0 + (58.0 - 86.0) * t;
                let mut b = 246.0 + (237.0 - 246.0) * t;

                let left_leg = ((fx + 0.42 * (fy + 0.44)).abs() < 0.09)
                    && fy > -0.45
                    && fy < 0.45
                    && fx <= 0.06;
                let right_leg = ((fx - 0.42 * (fy + 0.44)).abs() < 0.09)
                    && fy > -0.45
                    && fy < 0.45
                    && fx >= -0.06;
                let crossbar = (fy - 0.14).abs() < 0.075 && fx.abs() < 0.23;

                if left_leg || right_leg || crossbar {
                    r = 250.0;
                    g = 252.0;
                    b = 255.0;
                }
                out.push(b as u8);
                out.push(g as u8);
                out.push(r as u8);
                out.push((alpha * 255.0) as u8);
            } else {
                out.extend_from_slice(&[0, 0, 0, 0]);
            }
        }
    }

    // AND mask (all 0 since alpha channel carries transparency)
    out.resize(out.len() + mask_bytes as usize, 0);
    out
}
