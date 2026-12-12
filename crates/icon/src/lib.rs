//! The mondeck icon, drawn in code.
//!
//! Drawing it instead of shipping image files gives a sharp icon at whatever
//! size the notification area asks for, and lets the build script produce
//! the `.ico` for the executable from the same shapes.

/// Samples per pixel along each axis, for anti-aliasing.
const SAMPLES: u32 = 4;

/// Below this size the rays of the sun are left out: they would only blur.
const DETAIL_FROM: u32 = 32;

const BEZEL: [f32; 3] = rgb(0x0F, 0x6C, 0xBD);
const SCREEN_TOP: [f32; 3] = rgb(0x60, 0xCD, 0xFF);
const SCREEN_BOTTOM: [f32; 3] = rgb(0x2A, 0xA0, 0xF0);
const SUN: [f32; 3] = rgb(0xFF, 0xFF, 0xFF);

const fn rgb(red: u8, green: u8, blue: u8) -> [f32; 3] {
    [
        red as f32 / 255.0,
        green as f32 / 255.0,
        blue as f32 / 255.0,
    ]
}

/// A square image. Pixels are RGBA with straight (not premultiplied) alpha,
/// in rows from top to bottom.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bitmap {
    pub size: u32,
    pub rgba: Vec<u8>,
}

impl Bitmap {
    /// The pixel at a position, as `[red, green, blue, alpha]`.
    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let start = ((y * self.size + x) * 4) as usize;
        [
            self.rgba[start],
            self.rgba[start + 1],
            self.rgba[start + 2],
            self.rgba[start + 3],
        ]
    }
}

/// Draws the icon at `size` × `size` pixels.
pub fn render(size: u32) -> Bitmap {
    let detailed = size >= DETAIL_FROM;
    let mut rgba = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            // Average the colour over a grid of sample points in the pixel.
            let mut sum = [0.0f32; 3];
            let mut covered = 0u32;
            for sample_y in 0..SAMPLES {
                for sample_x in 0..SAMPLES {
                    let u = (x as f32 + (sample_x as f32 + 0.5) / SAMPLES as f32) / size as f32;
                    let v = (y as f32 + (sample_y as f32 + 0.5) / SAMPLES as f32) / size as f32;
                    if let Some(color) = color_at(u, v, detailed) {
                        for (total, channel) in sum.iter_mut().zip(color) {
                            *total += channel;
                        }
                        covered += 1;
                    }
                }
            }
            let color = sum.map(|total| {
                if covered == 0 {
                    0.0
                } else {
                    total / covered as f32
                }
            });
            let alpha = covered as f32 / (SAMPLES * SAMPLES) as f32;
            rgba.extend(color.map(to_byte));
            rgba.push(to_byte(alpha));
        }
    }
    Bitmap { size, rgba }
}

fn to_byte(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Colour of the icon at a point of the unit square, or `None` outside it.
fn color_at(u: f32, v: f32, detailed: bool) -> Option<[f32; 3]> {
    // A monitor: bezel, screen, neck and foot, with a sun on the screen.
    const SCREEN: (f32, f32, f32, f32) = (0.05, 0.11, 0.95, 0.71);
    const INSET: f32 = 0.06;
    const SUN_CENTER: (f32, f32) = (0.5, 0.41);

    let (left, top, right, bottom) = SCREEN;
    if in_rounded_rect(
        u,
        v,
        left + INSET,
        top + INSET,
        right - INSET,
        bottom - INSET,
        0.04,
    ) {
        let (dx, dy) = (u - SUN_CENTER.0, v - SUN_CENTER.1);
        let distance = dx.hypot(dy);
        let disc = if detailed { 0.085 } else { 0.125 };
        if distance <= disc || (detailed && on_ray(dx, dy, distance)) {
            return Some(SUN);
        }
        let t = ((v - top) / (bottom - top)).clamp(0.0, 1.0);
        return Some([0, 1, 2].map(|i| SCREEN_TOP[i] + (SCREEN_BOTTOM[i] - SCREEN_TOP[i]) * t));
    }
    let bezel = in_rounded_rect(u, v, left, top, right, bottom, 0.09);
    let neck = (0.44..=0.56).contains(&u) && (bottom..=0.82).contains(&v);
    let foot = in_rounded_rect(u, v, 0.27, 0.80, 0.73, 0.90, 0.04);
    (bezel || neck || foot).then_some(BEZEL)
}

/// True on one of the eight rays around the sun.
fn on_ray(dx: f32, dy: f32, distance: f32) -> bool {
    const INNER: f32 = 0.125;
    const OUTER: f32 = 0.185;
    const HALF_WIDTH: f32 = 0.02;
    if !(INNER..=OUTER).contains(&distance) {
        return false;
    }
    // Distance to the nearest of the eight ray axes, which are 45° apart.
    let step = std::f32::consts::FRAC_PI_4;
    let angle = dy.atan2(dx);
    let off_axis = angle - (angle / step).round() * step;
    (off_axis.sin() * distance).abs() <= HALF_WIDTH
}

fn in_rounded_rect(
    u: f32,
    v: f32,
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
    radius: f32,
) -> bool {
    // Distance from the point to the rectangle shrunk by the radius.
    let dx = (left + radius - u).max(u - (right - radius)).max(0.0);
    let dy = (top + radius - v).max(v - (bottom - radius)).max(0.0);
    dx.hypot(dy) <= radius
}

const ICON_DIR_LEN: usize = 6;
const ICON_ENTRY_LEN: usize = 16;
const BITMAP_HEADER_LEN: u32 = 40;

/// Encodes the icon at the given sizes as a Windows `.ico` file.
pub fn ico(sizes: &[u32]) -> Vec<u8> {
    let images: Vec<(u32, Vec<u8>)> = sizes
        .iter()
        .map(|&size| (size, dib(&render(size))))
        .collect();

    let mut file = Vec::new();
    file.extend(0u16.to_le_bytes()); // reserved
    file.extend(1u16.to_le_bytes()); // type: icon
    file.extend((images.len() as u16).to_le_bytes());

    let mut offset = ICON_DIR_LEN + ICON_ENTRY_LEN * images.len();
    for (size, image) in &images {
        // A width or height of 256 is stored as 0.
        let dimension = u8::try_from(*size).unwrap_or(0);
        file.extend([dimension, dimension, 0, 0]); // width, height, colours, reserved
        file.extend(1u16.to_le_bytes()); // planes
        file.extend(32u16.to_le_bytes()); // bits per pixel
        file.extend((image.len() as u32).to_le_bytes());
        file.extend((offset as u32).to_le_bytes());
        offset += image.len();
    }
    for (_, image) in images {
        file.extend(image);
    }
    file
}

/// An icon image: a bitmap header, the pixels as BGRA from the bottom row
/// up, and a one-bit transparency mask that 32-bit icons leave empty.
fn dib(bitmap: &Bitmap) -> Vec<u8> {
    let size = bitmap.size;
    let mask_row = size.div_ceil(32) * 4;

    let mut image = Vec::new();
    image.extend(BITMAP_HEADER_LEN.to_le_bytes());
    image.extend(size.to_le_bytes()); // width
    image.extend((size * 2).to_le_bytes()); // height of pixels plus mask
    image.extend(1u16.to_le_bytes()); // planes
    image.extend(32u16.to_le_bytes()); // bits per pixel
    image.extend(0u32.to_le_bytes()); // no compression
    image.extend((size * size * 4).to_le_bytes());
    image.extend([0u8; 16]); // resolution and palette, unused

    for y in (0..size).rev() {
        for x in 0..size {
            let [red, green, blue, alpha] = bitmap.pixel(x, y);
            image.extend([blue, green, red, alpha]);
        }
    }
    image.resize(image.len() + (mask_row * size) as usize, 0);
    image
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pixel that contains a point of the unit square.
    fn at(bitmap: &Bitmap, u: f32, v: f32) -> [u8; 4] {
        let scale = bitmap.size as f32;
        bitmap.pixel((u * scale) as u32, (v * scale) as u32)
    }

    fn le_u16(bytes: &[u8], offset: usize) -> u16 {
        u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
    }

    fn le_u32(bytes: &[u8], offset: usize) -> u32 {
        u32::from_le_bytes([
            bytes[offset],
            bytes[offset + 1],
            bytes[offset + 2],
            bytes[offset + 3],
        ])
    }

    #[test]
    fn bitmap_has_four_bytes_per_pixel() {
        for size in [16, 20, 24, 32, 48, 256] {
            let bitmap = render(size);
            assert_eq!(bitmap.size, size);
            assert_eq!(bitmap.rgba.len(), (size * size * 4) as usize);
        }
    }

    #[test]
    fn shapes_are_where_they_belong() {
        for size in [16, 24, 32, 64, 128] {
            let bitmap = render(size);
            // Corners and the gap beside the neck are empty.
            assert_eq!(at(&bitmap, 0.01, 0.01)[3], 0, "size {size}");
            assert_eq!(at(&bitmap, 0.99, 0.99)[3], 0, "size {size}");
            assert_eq!(at(&bitmap, 0.2, 0.76)[3], 0, "size {size}");
            // The sun is white, the screen around it blue, the stand opaque.
            assert_eq!(at(&bitmap, 0.5, 0.41), [255, 255, 255, 255], "size {size}");
            let [red, _, blue, alpha] = at(&bitmap, 0.2, 0.5);
            assert!(alpha == 255 && blue > red, "size {size}");
            assert_eq!(at(&bitmap, 0.5, 0.86)[3], 255, "size {size}");
        }
    }

    #[test]
    fn edges_are_anti_aliased() {
        let bitmap = render(32);
        assert!(
            bitmap
                .rgba
                .chunks(4)
                .any(|pixel| pixel[3] > 0 && pixel[3] < 255)
        );
    }

    #[test]
    fn rays_appear_only_at_larger_sizes() {
        // A point on the ray pointing right, outside the disc of both variants.
        let on_ray = |size| at(&render(size), 0.5 + 0.155, 0.41) == [255, 255, 255, 255];
        assert!(on_ray(64));
        assert!(!on_ray(16));
    }

    #[test]
    fn ico_directory_describes_every_image() {
        let sizes = [16, 32, 256];
        let file = ico(&sizes);
        assert_eq!(le_u16(&file, 0), 0);
        assert_eq!(le_u16(&file, 2), 1);
        assert_eq!(le_u16(&file, 4), 3);

        let mut expected_offset = ICON_DIR_LEN + ICON_ENTRY_LEN * sizes.len();
        for (index, size) in sizes.into_iter().enumerate() {
            let entry = ICON_DIR_LEN + ICON_ENTRY_LEN * index;
            let dimension = if size == 256 { 0 } else { size as u8 };
            assert_eq!(file[entry], dimension);
            assert_eq!(file[entry + 1], dimension);
            assert_eq!(le_u16(&file, entry + 4), 1);
            assert_eq!(le_u16(&file, entry + 6), 32);

            let length = le_u32(&file, entry + 8) as usize;
            let offset = le_u32(&file, entry + 12) as usize;
            assert_eq!(offset, expected_offset);
            assert_eq!(
                length,
                (40 + size * size * 4 + size.div_ceil(32) * 4 * size) as usize
            );

            // Each image starts with its own bitmap header.
            assert_eq!(le_u32(&file, offset), 40);
            assert_eq!(le_u32(&file, offset + 4), size);
            assert_eq!(le_u32(&file, offset + 8), size * 2);
            assert_eq!(le_u16(&file, offset + 14), 32);
            expected_offset += length;
        }
        assert_eq!(file.len(), expected_offset);
    }

    #[test]
    fn ico_pixels_are_bgra_from_the_bottom_up() {
        let size = 16;
        let bitmap = render(size);
        let file = ico(&[size]);
        let pixels = ICON_DIR_LEN + ICON_ENTRY_LEN + 40;
        // First stored pixel is the bottom-left one; then check one in the
        // middle of the screen, where red and blue differ.
        let stored = |x: u32, y: u32| {
            let start = pixels + (((size - 1 - y) * size + x) * 4) as usize;
            [
                file[start + 2],
                file[start + 1],
                file[start],
                file[start + 3],
            ]
        };
        assert_eq!(stored(0, size - 1), bitmap.pixel(0, size - 1));
        assert_eq!(stored(3, 8), bitmap.pixel(3, 8));
        assert_ne!(bitmap.pixel(3, 8)[0], bitmap.pixel(3, 8)[2]);
    }
}
