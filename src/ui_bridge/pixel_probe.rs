//! Verify the actual shared icon primitive at fractional physical positions.
use crate::PixelProbeWindow;
use slint::{ComponentHandle, Timer, TimerMode};
use std::{cell::RefCell, rc::Rc, time::Duration};

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    use slint::winit_030::winit::platform::windows::WindowAttributesExtWindows;
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("software".into())
        .with_winit_window_attributes_hook(|a| {
            a.with_active(false)
                .with_skip_taskbar(true)
                .with_decorations(false)
                .with_resizable(false)
        })
        .select()?;
    let scene = PixelProbeWindow::new()?;
    let frames = Rc::new(RefCell::new(Vec::<Vec<u8>>::new()));
    let results = frames.clone();
    let weak = scene.as_weak();
    let timer = Timer::default();
    timer.start(TimerMode::Repeated, Duration::from_millis(100), move || {
        let scene = weak.upgrade().expect("Pixel scene survives");
        let image = scene
            .window()
            .take_snapshot()
            .expect("Actual raster snapshot");
        results.borrow_mut().push(
            image
                .as_slice()
                .iter()
                .flat_map(|p| [p.r, p.g, p.b, p.a])
                .collect(),
        );
        let next = results.borrow().len();
        if next == 11 {
            slint::quit_event_loop().expect("Pixel probe quits");
        } else {
            scene.set_shift(next as f32 / 10.0);
        }
    });
    scene.run()?;
    // Brightness of the icon over the background, per frame. A moving icon must
    // keep the same visible energy; a varying sum is the "glow pulse" the owner saw.
    let background = [0x18_i64, 0x24, 0x3b];
    let energy: Vec<i64> = frames
        .borrow()
        .iter()
        .map(|frame| {
            frame
                .as_chunks::<4>()
                .0
                .iter()
                .map(|p| {
                    (0..3)
                        .map(|c| (i64::from(p[c]) - background[c]).abs())
                        .sum::<i64>()
                })
                .sum()
        })
        .collect();
    let (min, max) = (
        *energy.iter().min().ok_or("No frames")?,
        *energy.iter().max().ok_or("No frames")?,
    );
    let mut sharp = frames.borrow().clone();
    sharp.sort();
    sharp.dedup();
    println!(
        "Icon energy across 11 sub-pixel steps: min {min}, max {max}, spread {:.2}%, {} distinct frames, scale {}",
        (max - min) as f64 * 100.0 / max.max(1) as f64,
        sharp.len(),
        scene.window().scale_factor()
    );
    if frames.borrow().len() != 11 || (max - min) * 100 > max {
        return Err("Moving icon brightness varies by more than 1%".into());
    }
    Ok(())
}
