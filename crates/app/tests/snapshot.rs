//! Renders the flyout without a screen and saves the pictures under
//! `target/tmp`, for a look at the interface after changing it. The last two
//! are the pictures of the README, which are kept in `docs`.
//!
//! Slint allows one platform per process, bound to one thread, so everything
//! lives in a single test.

#![cfg(windows)]

use std::fs::File;
use std::io::BufWriter;
use std::path::PathBuf;
use std::rc::Rc;

use mondeck::model;
use mondeck::ui::{Flyout, MonitorData, Theme};
use mondeck_core::layout::{Choice, Control, MonitorLayout};
use mondeck_core::state::{Level, MonitorState};
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, PlatformError, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, Rgb8Pixel, VecModel};

/// Render at twice the size, so that details can be judged.
const SCALE: f32 = 2.0;

struct Headless {
    window: Rc<MinimalSoftwareWindow>,
}

impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.window.clone())
    }
}

struct Picture {
    width: u32,
    height: u32,
    pixels: Vec<Rgb8Pixel>,
}

impl Picture {
    fn count(&self, color: (u8, u8, u8)) -> usize {
        self.pixels
            .iter()
            .filter(|pixel| (pixel.r, pixel.g, pixel.b) == color)
            .count()
    }

    fn save(&self, name: &str) -> PathBuf {
        let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}.png"));
        let file = BufWriter::new(File::create(&path).expect("picture file"));
        let mut encoder = png::Encoder::new(file, self.width, self.height);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let bytes: Vec<u8> = self
            .pixels
            .iter()
            .flat_map(|pixel| [pixel.r, pixel.g, pixel.b])
            .collect();
        encoder
            .write_header()
            .and_then(|mut writer| writer.write_image_data(&bytes))
            .expect("picture written");
        println!("saved {}", path.display());
        path
    }
}

/// Draws the flyout at the size its content asks for. Slint builds the rows
/// while drawing, so the size is only right from the second frame on; the
/// application waits for it in the same way before it reveals the flyout.
fn render(window: &MinimalSoftwareWindow, flyout: &Flyout) -> Picture {
    let mut picture = draw(window, flyout);
    for _ in 0..3 {
        let settled = (flyout.get_content_height() * SCALE).round() as u32 == picture.height;
        if settled {
            return picture;
        }
        picture = draw(window, flyout);
    }
    panic!("the flyout does not settle on a height");
}

fn draw(window: &MinimalSoftwareWindow, flyout: &Flyout) -> Picture {
    let width = (flyout.get_content_width() * SCALE).round() as u32;
    let height = (flyout.get_content_height() * SCALE).round() as u32;
    window.set_size(slint::PhysicalSize::new(width, height));
    window.request_redraw();

    let mut pixels = vec![Rgb8Pixel::default(); (width * height) as usize];
    let drawn = window.draw_if_needed(|renderer| {
        renderer.render(&mut pixels, width as usize);
    });
    assert!(drawn, "the window had something to draw");
    Picture {
        width,
        height,
        pixels,
    }
}

fn choice(label: &str) -> Choice {
    Choice {
        id: label.to_lowercase(),
        label: label.to_owned(),
        code: 0x60,
        value: 0,
        source: None,
        resolution: None,
    }
}

fn sample_states() -> Vec<MonitorState> {
    let desk = MonitorState {
        key: "desk".to_owned(),
        layout: MonitorLayout {
            name: "LG 38WR85QC".to_owned(),
            brightness: true,
            volume: true,
            mute: true,
            inputs: vec![
                choice("USB-C"),
                choice("DP"),
                choice("HDMI 1"),
                choice("HDMI 2"),
            ],
            controls: vec![
                Control {
                    id: "usb".to_owned(),
                    label: "USB".to_owned(),
                    options: vec![choice("USB-C"), choice("USB-B")],
                    toggle: None,
                },
                Control {
                    id: "pbp".to_owned(),
                    label: "PBP".to_owned(),
                    options: vec![choice("Off"), choice("1:1"), choice("2:1")],
                    toggle: None,
                },
            ],
            own_input: None,
        },
        online: true,
        brightness: Some(Level {
            value: 35,
            max: 100,
        }),
        volume: Some(Level {
            value: 25,
            max: 100,
        }),
        muted: Some(false),
        input: Some(0),
        controls: vec![Some(1), Some(0)],
    };
    let side = MonitorState {
        key: "side".to_owned(),
        layout: MonitorLayout {
            name: "DELL U2720Q".to_owned(),
            brightness: true,
            volume: true,
            mute: true,
            inputs: vec![choice("DP 1"), choice("HDMI 1")],
            controls: Vec::new(),
            own_input: None,
        },
        online: false,
        brightness: Some(Level {
            value: 100,
            max: 100,
        }),
        volume: Some(Level { value: 0, max: 100 }),
        muted: Some(true),
        input: None,
        controls: Vec::new(),
    };
    vec![desk, side]
}

/// The same monitors as the README shows them: both answering, and the USB
/// port where the input is.
fn readme_states() -> Vec<MonitorState> {
    let mut states = sample_states();
    states[0].controls = vec![Some(0), Some(0)];
    let side = &mut states[1];
    side.online = true;
    side.brightness = Some(Level {
        value: 60,
        max: 100,
    });
    side.volume = Some(Level {
        value: 40,
        max: 100,
    });
    side.muted = Some(false);
    side.input = Some(0);
    states
}

#[test]
fn flyout_renders_in_every_state() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Headless {
        window: window.clone(),
    }))
    .expect("no platform was set before");
    let flyout = Flyout::new().expect("the flyout is created");
    window.dispatch_event(WindowEvent::ScaleFactorChanged {
        scale_factor: SCALE,
    });
    flyout.show().expect("the flyout is shown");

    // Nothing to control: only the status line.
    flyout.set_status("No monitors with DDC/CI found".into());
    let empty = render(&window, &flyout);
    empty.save("flyout-empty");
    let empty_height = flyout.get_content_height();
    assert!(
        (40.0..150.0).contains(&empty_height),
        "height {empty_height}"
    );

    let rows: Vec<MonitorData> = sample_states().iter().map(model::monitor_data).collect();
    flyout.set_monitors(Rc::new(VecModel::from(rows)).into());
    flyout.set_status("".into());

    let dark = render(&window, &flyout);
    dark.save("flyout-dark");
    let full_height = flyout.get_content_height();
    assert!(full_height > empty_height + 200.0, "height {full_height}");
    // Surface in the corner, accent on the sliders and the active buttons.
    assert_eq!(
        (dark.pixels[0].r, dark.pixels[0].g, dark.pixels[0].b),
        (0x20, 0x20, 0x20)
    );
    assert!(
        dark.count((0x4c, 0xc2, 0xff)) > 2_000,
        "accent colour is visible"
    );

    flyout.global::<Theme>().set_dark(false);
    let light = render(&window, &flyout);
    light.save("flyout-light");
    assert_eq!(
        (light.pixels[0].r, light.pixels[0].g, light.pixels[0].b),
        (0xf3, 0xf3, 0xf3)
    );
    assert!(
        light.count((0x00, 0x67, 0xc0)) > 2_000,
        "accent colour is visible"
    );
    assert_eq!(
        light.count((0x4c, 0xc2, 0xff)),
        0,
        "nothing keeps the dark palette"
    );

    // A notice makes the flyout taller and uses the caution colour.
    flyout.global::<Theme>().set_dark(true);
    flyout.set_notice(
        "The configuration was not applied: config.toml: unknown field `wheel_stpe`".into(),
    );
    flyout.set_notice_is_problem(true);
    let notice = render(&window, &flyout);
    notice.save("flyout-notice");
    assert!(flyout.get_content_height() > full_height + 20.0);
    assert!(
        notice.count((0x43, 0x35, 0x19)) > 2_000,
        "caution colour is visible"
    );

    // The pictures of the README, in both palettes.
    flyout.set_notice("".into());
    flyout.set_notice_is_problem(false);
    let rows: Vec<MonitorData> = readme_states().iter().map(model::monitor_data).collect();
    flyout.set_monitors(Rc::new(VecModel::from(rows)).into());
    render(&window, &flyout).save("flyout-readme-dark");
    flyout.global::<Theme>().set_dark(false);
    render(&window, &flyout).save("flyout-readme-light");
}
