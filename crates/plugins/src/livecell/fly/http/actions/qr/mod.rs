//! 纯 Rust 零外部依赖 QR 码（ISO/IEC 18004，Byte 模式，纠错等级 L，Version 1..=14）本地 SVG 渲染器。
//! 用于 TOTP 绑定页的 `otpauth://` 二维码，避免外链二维码服务泄露密钥。

mod encode;

use encode::encode_data;
use kxed_livecell::Html;

const ALIGN_CENTERS: [&[usize]; 14] = [
    &[],
    &[6, 18],
    &[6, 22],
    &[6, 26],
    &[6, 30],
    &[6, 34],
    &[6, 22, 38],
    &[6, 24, 42],
    &[6, 26, 46],
    &[6, 28, 50],
    &[6, 30, 54],
    &[6, 32, 58],
    &[6, 34, 62],
    &[6, 26, 46, 66],
];

/// 把 `data` 编码为带 4 模块静区的本地 `<svg>`；超过 Version 14 容量（458 字节）时返回 `None`。
pub(super) fn render_svg(data: &str, label: &str) -> Option<Html> {
    let (size, modules) = encode_matrix(data.as_bytes())?;
    let quiet = 4usize;
    let total = size + quiet * 2;
    let mut path = String::with_capacity(size * size * 2);
    for y in 0..size {
        let mut x = 0;
        while x < size {
            if modules[y * size + x] {
                let start = x;
                while x < size && modules[y * size + x] {
                    x += 1;
                }
                let run = x - start;
                use std::fmt::Write;
                let _ = write!(path, "M{},{}h{}v1h-{}z", start + quiet, y + quiet, run, run);
            } else {
                x += 1;
            }
        }
    }
    let escaped = escape_attr(label);
    let svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {total} {total}\" role=\"img\" aria-label=\"{escaped}\" shape-rendering=\"crispEdges\">\
<rect width=\"{total}\" height=\"{total}\" fill=\"#ffffff\"/>\
<path fill=\"#000000\" d=\"{path}\"/></svg>"
    );
    Some(Html::dangerously_from_raw(svg))
}

fn escape_attr(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(ch),
        }
    }
    out
}

fn encode_matrix(data: &[u8]) -> Option<(usize, Vec<bool>)> {
    let (version, interleaved) = encode_data(data)?;
    let size = version * 4 + 17;
    let mut grid = vec![false; size * size];
    let mut reserved = vec![false; size * size];
    place_function_patterns(version, size, &mut grid, &mut reserved);
    place_data(size, &interleaved, &mut grid, &reserved);

    let mut best_grid = Vec::new();
    let mut best_penalty = u32::MAX;
    for mask in 0u8..8 {
        let mut candidate = grid.clone();
        apply_mask(size, mask, &mut candidate, &reserved);
        write_format(size, mask, &mut candidate);
        let penalty = penalty_score(size, &candidate);
        if penalty < best_penalty {
            best_penalty = penalty;
            best_grid = candidate;
        }
    }
    Some((size, best_grid))
}

fn set_fn(size: usize, x: usize, y: usize, dark: bool, grid: &mut [bool], res: &mut [bool]) {
    grid[y * size + x] = dark;
    res[y * size + x] = true;
}

fn place_function_patterns(version: usize, size: usize, grid: &mut [bool], res: &mut [bool]) {
    for &(ox, oy) in &[(0, 0), (size - 7, 0), (0, size - 7)] {
        for dy in -1isize..=7 {
            for dx in -1isize..=7 {
                let (x, y) = (ox as isize + dx, oy as isize + dy);
                if x < 0 || y < 0 || x >= size as isize || y >= size as isize {
                    continue;
                }
                let dist = (dx - 3).abs().max((dy - 3).abs());
                let dark = dist != 2 && dist != 4;
                set_fn(size, x as usize, y as usize, dark, grid, res);
            }
        }
    }
    for i in 8..(size - 8) {
        let dark = i % 2 == 0;
        set_fn(size, i, 6, dark, grid, res);
        set_fn(size, 6, i, dark, grid, res);
    }
    let centers = ALIGN_CENTERS[version - 1];
    for &cy in centers {
        for &cx in centers {
            if res[cy * size + cx] {
                continue;
            }
            for dy in -2isize..=2 {
                for dx in -2isize..=2 {
                    let dark = dx.abs().max(dy.abs()) != 1;
                    set_fn(
                        size,
                        (cx as isize + dx) as usize,
                        (cy as isize + dy) as usize,
                        dark,
                        grid,
                        res,
                    );
                }
            }
        }
    }
    for i in 0..9 {
        if i != 6 {
            res[8 * size + i] = true;
            res[i * size + 8] = true;
        }
    }
    for i in 0..8 {
        res[8 * size + (size - 1 - i)] = true;
        res[(size - 1 - i) * size + 8] = true;
    }
    set_fn(size, 8, size - 8, true, grid, res);
    if version >= 7 {
        let mut rem = version as u32;
        for _ in 0..12 {
            rem = (rem << 1) ^ ((rem >> 11) * 0x1F25);
        }
        let bits = ((version as u32) << 12) | rem;
        for i in 0..18 {
            let dark = ((bits >> i) & 1) != 0;
            let a = size - 11 + (i % 3);
            let b = i / 3;
            set_fn(size, a, b, dark, grid, res);
            set_fn(size, b, a, dark, grid, res);
        }
    }
}

fn place_data(size: usize, data: &[u8], grid: &mut [bool], res: &[bool]) {
    let mut bit_idx = 0usize;
    let total_bits = data.len() * 8;
    let mut right = size as isize - 1;
    let mut upward = true;
    while right >= 1 {
        if right == 6 {
            right -= 1;
        }
        for step in 0..size {
            let y = if upward { size - 1 - step } else { step };
            for dx in 0..2 {
                let x = (right - dx) as usize;
                if res[y * size + x] {
                    continue;
                }
                let dark = if bit_idx < total_bits {
                    ((data[bit_idx >> 3] >> (7 - (bit_idx & 7))) & 1) != 0
                } else {
                    false
                };
                grid[y * size + x] = dark;
                bit_idx += 1;
            }
        }
        upward = !upward;
        right -= 2;
    }
}

fn apply_mask(size: usize, mask: u8, grid: &mut [bool], res: &[bool]) {
    for y in 0..size {
        for x in 0..size {
            if res[y * size + x] {
                continue;
            }
            let flip = match mask {
                0 => (x + y) % 2 == 0,
                1 => y % 2 == 0,
                2 => x % 3 == 0,
                3 => (x + y) % 3 == 0,
                4 => (y / 2 + x / 3) % 2 == 0,
                5 => (x * y) % 2 + (x * y) % 3 == 0,
                6 => ((x * y) % 2 + (x * y) % 3) % 2 == 0,
                _ => ((x + y) % 2 + (x * y) % 3) % 2 == 0,
            };
            if flip {
                grid[y * size + x] = !grid[y * size + x];
            }
        }
    }
}

fn write_format(size: usize, mask: u8, grid: &mut [bool]) {
    let data = (0b01u32 << 3) | u32::from(mask);
    let mut rem = data;
    for _ in 0..10 {
        rem = (rem << 1) ^ ((rem >> 9) * 0x537);
    }
    let bits = ((data << 10) | rem) ^ 0x5412;
    for i in 0..15 {
        let dark = ((bits >> i) & 1) != 0;
        let (x1, y1) = match i {
            0..=5 => (8, i),
            6 => (8, 7),
            7 => (8, 8),
            8 => (7, 8),
            _ => (14 - i, 8),
        };
        grid[y1 * size + x1] = dark;
        let (x2, y2) = if i < 8 {
            (size - 1 - i, 8)
        } else {
            (8, size - 15 + i)
        };
        grid[y2 * size + x2] = dark;
    }
}

fn penalty_score(size: usize, grid: &[bool]) -> u32 {
    let mut score = 0u32;
    for y in 0..size {
        let (mut run_h, mut run_v) = (1u32, 1u32);
        for x in 1..size {
            if grid[y * size + x] == grid[y * size + x - 1] {
                run_h += 1;
                if run_h == 5 {
                    score += 3;
                } else if run_h > 5 {
                    score += 1;
                }
            } else {
                run_h = 1;
            }
            if grid[x * size + y] == grid[(x - 1) * size + y] {
                run_v += 1;
                if run_v == 5 {
                    score += 3;
                } else if run_v > 5 {
                    score += 1;
                }
            } else {
                run_v = 1;
            }
        }
    }
    score
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_valid_svg_for_otpauth_uri() {
        let uri = "otpauth://totp/kxed:alice@example.com?secret=JBSWY3DPEHPK3PXP&issuer=kxed";
        let svg = render_svg(uri, "TOTP QR").expect("fits in V1..=V14");
        let html = svg.into_string();
        assert!(html.starts_with("<svg "));
        assert!(html.contains("role=\"img\""));
        assert!(html.contains("aria-label=\"TOTP QR\""));
        assert!(html.contains("viewBox=\"0 0 "));
        assert!(html.contains("<path fill=\"#000000\" d=\"M"));
    }

    #[test]
    fn finder_pattern_corners_are_dark() {
        let (size, grid) = encode_matrix(b"otpauth://totp/app:u?secret=ABCDEF").unwrap();
        assert_eq!(size, 29);
        assert!(grid[0]);
        assert!(grid[size - 1]);
        assert!(grid[(size - 1) * size]);
    }
}
