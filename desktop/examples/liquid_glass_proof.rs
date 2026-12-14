use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use slint::{ComponentHandle, LogicalSize, RenderingState, WindowSize};

#[path = "../src/snapshot.rs"]
mod snapshot;

slint::slint! {
    #[edition = "1.19"]
    import { HarmoniaTheme } from "ui/theme.slint";

    export component LiquidGlassProofWindow inherits Window {
        in-out property <float> sweep-phase: 0.0;

        title: "Harmonia Liquid Glass Proof (Slint 1.19.1)";
        preferred-width: 1280px;
        preferred-height: 720px;
        background: HarmoniaTheme.bg-main;

        // Background geometry layer behind all test cards to prove true refraction/blur vs alpha-only
        Rectangle {
            x: 0px;
            y: 0px;
            width: 100%;
            height: 100%;
            background: HarmoniaTheme.bg-main;

            // High-frequency Soft Blue & light graphite bars passing continuously behind all three test zones
            for i in [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17]: Rectangle {
                x: 40px + i * 68px + root.sweep-phase * 12px;
                y: 96px;
                width: 18px;
                height: 540px;
                border-radius: 4px;
                background: mod(i, 2) == 0 ? HarmoniaTheme.accent-primary : HarmoniaTheme.surface-elevated;
                opacity: mod(i, 3) == 0 ? 0.65 : 0.35;
            }

            // Horizontal high-contrast reference band & crisp typography crossing beneath all cards
            Rectangle {
                x: 32px;
                y: 290px;
                width: parent.width - 64px;
                height: 76px;
                border-radius: HarmoniaTheme.radius-control;
                background: HarmoniaTheme.surface-card;
                border-width: 1px;
                border-color: HarmoniaTheme.accent-border;

                HorizontalLayout {
                    padding-left: 24px;
                    padding-right: 24px;
                    spacing: 24px;
                    alignment: space-between;

                    for lbl in ["REF SIGNAL // 01", "GRAPHITE × SOFT BLUE", "СИГНАЛ // 02", "FEMTOVG BLUR CHECK", "REF SIGNAL // 03"]: Text {
                        text: lbl;
                        font-size: 16px;
                        font-weight: 700;
                        color: HarmoniaTheme.accent-bright;
                        vertical-alignment: center;
                    }
                }
            }
        }

        // Foreground Comparison Grid + Floating Layered Glass Overlay
        VerticalLayout {
            x: 0px;
            y: 0px;
            width: 100%;
            height: 100%;
            padding: HarmoniaTheme.space-xl;
            spacing: HarmoniaTheme.space-lg;

            // Header bar (Tier 2 sticky glass strip)
            Rectangle {
                height: 54px;
                border-radius: HarmoniaTheme.radius-panel;
                background: HarmoniaTheme.glass-header-bg;
                border-width: 1px;
                border-color: HarmoniaTheme.border-standard;
                backdrop-blur: HarmoniaTheme.blur-floating;
                clip: true;

                Rectangle {
                    x: 16px;
                    y: 0px;
                    width: max(0px, parent.width - 32px);
                    height: 1px;
                    background: HarmoniaTheme.border-highlight;
                }

                HorizontalLayout {
                    padding-left: HarmoniaTheme.space-lg;
                    padding-right: HarmoniaTheme.space-lg;
                    alignment: space-between;

                    Text {
                        text: "Harmonia Liquid Glass Proof — Slint 1.19.1";
                        font-size: HarmoniaTheme.font-section;
                        font-weight: 600;
                        color: HarmoniaTheme.text-primary;
                        vertical-alignment: center;
                    }

                    Rectangle {
                        y: (parent.height - 28px) / 2;
                        width: badge-row.preferred-width;
                        height: 28px;
                        border-radius: HarmoniaTheme.radius-input;
                        background: HarmoniaTheme.accent-subtle-bg;
                        border-width: 1px;
                        border-color: HarmoniaTheme.accent-border;

                        badge-row := HorizontalLayout {
                            padding-left: 12px;
                            padding-right: 12px;
                            spacing: 6px;
                            Rectangle {
                                y: (parent.height - 6px) / 2;
                                width: 6px;
                                height: 6px;
                                border-radius: 3px;
                                background: HarmoniaTheme.accent-primary;
                            }
                            Text {
                                text: "Graphite × Soft Blue";
                                font-size: HarmoniaTheme.font-meta;
                                font-weight: 500;
                                color: HarmoniaTheme.text-primary;
                                vertical-alignment: center;
                            }
                        }
                    }
                }
            }

            // Three side-by-side glass comparison panels directly over the high-contrast bars/text
            HorizontalLayout {
                vertical-stretch: 1;
                spacing: HarmoniaTheme.space-lg;

                // Panel A: Tier 1 Opaque Base Graphite (0px blur, no shadow)
                Rectangle {
                    horizontal-stretch: 1;
                    border-radius: HarmoniaTheme.radius-card;
                    background: HarmoniaTheme.bg-stage;
                    border-width: 1px;
                    border-color: HarmoniaTheme.border-subtle;

                    VerticalLayout {
                        padding: HarmoniaTheme.space-xl;
                        spacing: HarmoniaTheme.space-sm;
                        alignment: start;

                        Text {
                            text: "1. Opaque Stage (#151A20)";
                            font-size: HarmoniaTheme.font-card-title;
                            font-weight: 600;
                            color: HarmoniaTheme.text-primary;
                        }
                        Text {
                            text: "Tier 1 base canvas. 0px blur, no shadow. Completely blocks backdrop pattern.";
                            font-size: HarmoniaTheme.font-meta;
                            color: HarmoniaTheme.text-secondary;
                            wrap: word-wrap;
                        }
                        Rectangle { vertical-stretch: 1; }
                        Text {
                            text: "Контраст текста: #F2F5F8 / #B0BAC5 / #8F9AA6";
                            font-size: HarmoniaTheme.font-micro;
                            color: HarmoniaTheme.text-muted;
                            wrap: word-wrap;
                        }
                    }
                }

                // Panel B: Tier 2 Translucent Graphite WITHOUT backdrop-blur (0px blur)
                Rectangle {
                    horizontal-stretch: 1;
                    border-radius: HarmoniaTheme.radius-card;
                    background: HarmoniaTheme.glass-card-bg;
                    border-width: 1px;
                    border-color: HarmoniaTheme.border-standard;
                    clip: true;

                    Rectangle {
                        x: 12px;
                        y: 0px;
                        width: max(0px, parent.width - 24px);
                        height: 1px;
                        background: HarmoniaTheme.border-elevated;
                    }

                    VerticalLayout {
                        padding: HarmoniaTheme.space-xl;
                        spacing: HarmoniaTheme.space-sm;
                        alignment: start;

                        Text {
                            text: "2. Translucent Only (0px blur)";
                            font-size: HarmoniaTheme.font-card-title;
                            font-weight: 600;
                            color: HarmoniaTheme.text-primary;
                        }
                        Text {
                            text: "Alpha fill (#1B222AC2) + specular top rim. Backdrop bars and letters stay sharp.";
                            font-size: HarmoniaTheme.font-meta;
                            color: HarmoniaTheme.text-secondary;
                            wrap: word-wrap;
                        }
                        Rectangle { vertical-stretch: 1; }
                        Text {
                            text: "Поверхность без размытия — фон просвечивает чётко";
                            font-size: HarmoniaTheme.font-micro;
                            color: HarmoniaTheme.text-muted;
                            wrap: word-wrap;
                        }
                    }
                }

                // Panel C: Tier 3 Real Liquid Glass (backdrop-blur: 20px + specular rim + elevation shadow)
                Rectangle {
                    horizontal-stretch: 1;
                    border-radius: HarmoniaTheme.radius-card;
                    background: HarmoniaTheme.glass-floating-bg;
                    border-width: 1px;
                    border-color: HarmoniaTheme.border-elevated;
                    backdrop-blur: HarmoniaTheme.blur-floating;
                    drop-shadow-blur: 22px;
                    drop-shadow-offset-y: 8px;
                    drop-shadow-color: HarmoniaTheme.shadow-floating;
                    clip: true;

                    Rectangle {
                        x: 12px;
                        y: 0px;
                        width: max(0px, parent.width - 24px);
                        height: 1px;
                        background: HarmoniaTheme.border-highlight;
                    }

                    VerticalLayout {
                        padding: HarmoniaTheme.space-xl;
                        spacing: HarmoniaTheme.space-sm;
                        alignment: start;

                        Text {
                            text: "3. Liquid Glass (20px blur)";
                            font-size: HarmoniaTheme.font-card-title;
                            font-weight: 600;
                            color: HarmoniaTheme.text-primary;
                        }
                        Text {
                            text: "Alpha #151A20EB + backdrop-blur: 20px + border-highlight + drop-shadow.";
                            font-size: HarmoniaTheme.font-meta;
                            color: HarmoniaTheme.text-secondary;
                            wrap: word-wrap;
                        }
                        Rectangle { vertical-stretch: 1; }
                        Text {
                            text: "Реальное размытие фона и мягкая глубина";
                            font-size: HarmoniaTheme.font-micro;
                            color: HarmoniaTheme.accent-bright;
                            wrap: word-wrap;
                        }
                    }
                }
            }

            // Bottom floating bar simulation (Tier 3 blur: 20px)
            Rectangle {
                height: 78px;
                border-radius: HarmoniaTheme.radius-panel;
                background: HarmoniaTheme.glass-player-bg;
                border-width: 1px;
                border-color: HarmoniaTheme.border-elevated;
                backdrop-blur: HarmoniaTheme.blur-floating;
                drop-shadow-blur: 24px;
                drop-shadow-offset-y: 8px;
                drop-shadow-color: HarmoniaTheme.shadow-floating;
                clip: true;

                Rectangle {
                    x: 16px;
                    y: 0px;
                    width: max(0px, parent.width - 32px);
                    height: 1px;
                    background: HarmoniaTheme.border-highlight;
                }

                HorizontalLayout {
                    padding-left: HarmoniaTheme.space-lg;
                    padding-right: HarmoniaTheme.space-lg;
                    spacing: HarmoniaTheme.space-lg;
                    alignment: space-between;

                    VerticalLayout {
                        alignment: center;
                        spacing: 2px;
                        Text {
                            text: "Ноктюрн в стекле · Arctic Echo";
                            font-size: HarmoniaTheme.font-body;
                            font-weight: 600;
                            color: HarmoniaTheme.text-primary;
                        }
                        Text {
                            text: "Плавающая нижняя панель плеера (20px blur)";
                            font-size: HarmoniaTheme.font-meta;
                            color: HarmoniaTheme.text-muted;
                        }
                    }

                    Rectangle {
                        y: (parent.height - 36px) / 2;
                        width: 164px;
                        height: 36px;
                        border-radius: HarmoniaTheme.radius-input;
                        background: HarmoniaTheme.accent-primary;

                        Text {
                            text: "Слушать · Soft Blue";
                            font-size: HarmoniaTheme.font-meta;
                            font-weight: 600;
                            color: HarmoniaTheme.text-on-accent;
                            horizontal-alignment: center;
                            vertical-alignment: center;
                        }
                    }
                }
            }
        }

        // Overlapping Tier 3 Floating Modal Strip spanning Panel B & C boundary (24px blur + stronger elevation)
        Rectangle {
            x: 680px;
            y: 382px;
            width: 390px;
            height: 144px;
            border-radius: HarmoniaTheme.radius-dialog;
            background: HarmoniaTheme.glass-modal-bg;
            border-width: 1px;
            border-color: HarmoniaTheme.accent-border;
            backdrop-blur: HarmoniaTheme.blur-modal;
            drop-shadow-blur: 28px;
            drop-shadow-offset-y: 12px;
            drop-shadow-color: HarmoniaTheme.shadow-floating;
            clip: true;

            Rectangle {
                x: 18px;
                y: 0px;
                width: max(0px, parent.width - 36px);
                height: 1px;
                background: HarmoniaTheme.border-highlight;
            }

            VerticalLayout {
                padding: HarmoniaTheme.space-lg;
                spacing: HarmoniaTheme.space-sm;

                Text {
                    text: "Layered Modal Overlay (24px blur)";
                    font-size: HarmoniaTheme.font-section;
                    font-weight: 600;
                    color: HarmoniaTheme.text-primary;
                }
                Text {
                    text: "Overlaps Panel 2, Panel 3, and background signal bars simultaneously.";
                    font-size: HarmoniaTheme.font-meta;
                    color: HarmoniaTheme.text-secondary;
                    wrap: word-wrap;
                }
                HorizontalLayout {
                    spacing: HarmoniaTheme.space-sm;
                    Rectangle {
                        height: 28px;
                        width: pill1.preferred-width + 20px;
                        border-radius: HarmoniaTheme.radius-input;
                        background: HarmoniaTheme.accent-subtle-bg;
                        border-width: 1px;
                        border-color: HarmoniaTheme.accent-border;
                        pill1 := Text {
                            text: "Подключено";
                            font-size: HarmoniaTheme.font-meta;
                            font-weight: 500;
                            color: HarmoniaTheme.accent-bright;
                            horizontal-alignment: center;
                            vertical-alignment: center;
                        }
                    }
                    Rectangle {
                        height: 28px;
                        width: pill2.preferred-width + 20px;
                        border-radius: HarmoniaTheme.radius-input;
                        background: HarmoniaTheme.glass-standard;
                        border-width: 1px;
                        border-color: HarmoniaTheme.border-standard;
                        pill2 := Text {
                            text: "0% Green / Neon";
                            font-size: HarmoniaTheme.font-meta;
                            font-weight: 500;
                            color: HarmoniaTheme.text-muted;
                            horizontal-alignment: center;
                            vertical-alignment: center;
                        }
                    }
                }
            }
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let out_path = args
        .iter()
        .position(|a| a == "--out")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from("desktop/docs/screenshots/phase1/liquid_glass_proof_femtovg.png")
        });

    let app = LiquidGlassProofWindow::new()?;
    app.window()
        .set_size(WindowSize::Logical(LogicalSize::new(1280.0, 720.0)));

    let frame_durations_us = Arc::new(Mutex::new(Vec::<u128>::new()));
    let current_frame_start = Arc::new(Mutex::new(None::<Instant>));

    let starts = current_frame_start.clone();
    let durations = frame_durations_us.clone();
    if let Err(err) = app
        .window()
        .set_rendering_notifier(move |state, api| match state {
            RenderingState::RenderingSetup => {
                println!("Renderer API initialized: {:?}", api);
            }
            RenderingState::BeforeRendering => {
                *starts.lock().unwrap() = Some(Instant::now());
            }
            RenderingState::AfterRendering => {
                if let Some(t0) = starts.lock().unwrap().take() {
                    durations.lock().unwrap().push(t0.elapsed().as_micros());
                }
            }
            RenderingState::RenderingTeardown => {}
            _ => {}
        })
    {
        println!(
            "RenderingNotifier unsupported on this backend ({:?}); running snapshot without per-frame callback timing.",
            err
        );
    }

    app.show()?;

    let weak = app.as_weak();
    let ticks = Arc::new(Mutex::new(0usize));
    let timer = slint::Timer::default();
    let out_clone = out_path.clone();
    let durations_done = frame_durations_us.clone();

    timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(32),
        move || {
            let Some(app) = weak.upgrade() else {
                return;
            };
            let mut n = ticks.lock().unwrap();
            *n += 1;
            app.set_sweep_phase((*n as f32) * 0.15);

            if *n == 12 {
                let t_snap = Instant::now();
                match app.window().take_snapshot() {
                    Ok(buf) => {
                        let w = buf.width();
                        let h = buf.height();
                        let snap_ms = t_snap.elapsed().as_secs_f64() * 1000.0;
                        if let Err(e) = snapshot::write_rgba_png(&out_clone, w, h, buf.as_bytes()) {
                            eprintln!("Failed to write proof PNG: {}", e);
                        } else {
                            println!(
                                "Saved proof snapshot {} ({}x{}) in {:.2} ms",
                                out_clone.display(),
                                w,
                                h,
                                snap_ms
                            );
                        }
                    }
                    Err(e) => {
                        eprintln!("take_snapshot failed: {:?}", e);
                    }
                }

                let samples = durations_done.lock().unwrap();
                if !samples.is_empty() {
                    let sum: u128 = samples.iter().sum();
                    let min = *samples.iter().min().unwrap();
                    let max = *samples.iter().max().unwrap();
                    let avg = sum as f64 / samples.len() as f64;
                    let steady: Vec<u128> = samples.iter().skip(1).copied().collect();
                    let steady_avg = if steady.is_empty() {
                        avg
                    } else {
                        steady.iter().sum::<u128>() as f64 / steady.len() as f64
                    };
                    println!(
                        "Frame render samples ({}): first={}us steady_avg={:.1}us ({:.2}ms) min={}us max={}us | all_us={:?}",
                        samples.len(),
                        samples[0],
                        steady_avg,
                        steady_avg / 1000.0,
                        min,
                        max,
                        *samples
                    );
                } else {
                    println!(
                        "Frame render samples: 0 (AfterRendering notifier did not record samples)"
                    );
                }
                let _ = slint::quit_event_loop();
            }
        },
    );

    slint::run_event_loop()?;
    Ok(())
}
