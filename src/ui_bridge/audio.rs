use crate::{AudioState, MainWindow, SalatiTray};
use salati::platform::windows::audio::{AudioError, SoundPlayer};
use slint::{ComponentHandle, Model};
use std::sync::{Arc, atomic::Ordering};
use std::{cell::RefCell, rc::Rc};

/// Name of the chosen output, and of the device behind the system default.
/// An empty name means the chosen output is not connected (or not read yet).
pub fn sync_output_name(main: &MainWindow) {
    let id = main.get_audio_output_id();
    let name = main
        .get_audio_outputs()
        .iter()
        .find(|output| {
            if id.is_empty() {
                output.fallback
            } else {
                output.id == id
            }
        })
        .map(|output| output.name)
        .unwrap_or_default();
    if main.get_audio_output_name() != name {
        main.set_audio_output_name(name);
    }
}

pub fn connect(window: &MainWindow, tray: &SalatiTray, player: Rc<RefCell<SoundPlayer>>) {
    let weak = window.as_weak();
    let active = player.borrow().active_generation();
    let completion_active = active.clone();
    let completion_weak = window.as_weak();
    player
        .borrow_mut()
        .set_completion_reporter(Arc::new(move |generation| {
            let active = completion_active.clone();
            let weak = completion_weak.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if active.load(Ordering::SeqCst) == generation
                    && let Some(window) = weak.upgrade()
                {
                    window.set_audio_prayer_index(-1);
                    if window.get_audio_state() != AudioState::Error {
                        window.set_audio_state(if window.get_muted() {
                            AudioState::Muted
                        } else {
                            AudioState::Stopped
                        });
                    }
                    window.invoke_audio_finished();
                }
            });
        }));
    player
        .borrow_mut()
        .set_reporter(Arc::new(move |generation, result| {
            if active.load(Ordering::SeqCst) != generation {
                return;
            }
            let active = active.clone();
            let weak = weak.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if active.load(Ordering::SeqCst) == generation
                    && let Some(window) = weak.upgrade()
                {
                    let succeeded = result.is_ok();
                    window.set_audio_state(if result.is_ok() {
                        AudioState::Requested
                    } else {
                        AudioState::Error
                    });
                    window.set_audio_error(
                        match result {
                            Err(AudioError::FileUnavailable) => {
                                if window.get_arabic() {
                                    "تعذر تحميل التسجيل المختار؛ اختر صوتاً آخر"
                                } else {
                                    "The selected recording could not be loaded; choose another sound"
                                }
                            }
                            Err(AudioError::OutputUnavailable) => {
                                if window.get_arabic() {
                                    "مخرج الصوت المختار غير متاح؛ اختر مخرجاً آخر"
                                } else {
                                    "Selected audio output is unavailable; choose another output"
                                }
                            }
                            Err(_) => {
                                if window.get_arabic() {
                                    "تعذر تشغيل الصوت؛ تحقق من جهاز الإخراج أو الملف"
                                } else {
                                    "Audio playback failed; check the output device or file"
                                }
                            }
                            Ok(()) => "",
                        }
                        .into(),
                    );
                    if succeeded {
                        window.invoke_audio_started();
                    } else {
                        window.invoke_audio_finished();
                    }
                }
            });
        }));
    let weak_outputs = window.as_weak();
    window.on_refresh_outputs(move || {
        let Some(main) = weak_outputs.upgrade() else {
            return;
        };
        if main.get_outputs_busy() {
            return;
        }
        main.set_outputs_busy(true);
        let weak = main.as_weak();
        std::thread::spawn(move || {
            let result = salati::platform::windows::audio::available_outputs()
                .map(|outputs| {
                    let default = salati::platform::windows::audio::default_output();
                    (outputs, default)
                })
                .map_err(|e| e.to_string());
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(main) = weak.upgrade() {
                    main.set_outputs_busy(false);
                    match result {
                        Ok((outputs, default)) => {
                            main.set_outputs_error("".into());
                            let (ids, names): (Vec<_>, Vec<_>) = outputs.into_iter().unzip();
                            let labels = salati::services::device_names::labels(&names);
                            main.set_audio_outputs(
                                Rc::new(slint::VecModel::from(
                                    ids.into_iter()
                                        .zip(labels)
                                        .map(|(id, label)| crate::AudioOutput {
                                            fallback: default.as_ref() == Some(&id),
                                            id: id.into(),
                                            name: label.title.into(),
                                            detail: label.detail.into(),
                                        })
                                        .collect::<Vec<_>>(),
                                ))
                                .into(),
                            );
                            main.set_outputs_loaded(true);
                            sync_output_name(&main);
                        }
                        Err(_) => main.set_outputs_error("unavailable".into()),
                    }
                }
            });
        });
    });
    let live_volume = player.clone();
    let weak = window.as_weak();
    window.on_preview_volume(move |volume| {
        if let Some(main) = weak.upgrade()
            && (main.get_sound_shared()
                || main.get_audio_prayer_index() < 0
                || main.get_audio_prayer_index() == main.get_sound_prayer_index())
        {
            live_volume
                .borrow_mut()
                .set_volume(volume.clamp(0, 100) as u8);
        }
    });
    let weak = window.as_weak();
    let preview = player.clone();
    window.on_play_prayer_audio(move |requested: i32| {
        let Some(window) = weak.upgrade() else {
            return;
        };
        if !(0..5).contains(&requested) {
            return;
        }
        let prayer = requested as usize;
        let index = window.get_sound_choices().row_data(prayer).unwrap_or(0);
        let choice = salati::services::sounds::SoundChoice::ALL
            .get(index as usize)
            .copied()
            .unwrap_or_default();
        let mut player = preview.borrow_mut();
        let volume = window
            .get_prayer_volumes()
            .row_data(prayer)
            .unwrap_or(70)
            .clamp(0, 100) as u8;
        player.set_volume(volume);
        window.set_audio_prayer_index(requested);
        let result = player.play(choice);
        let failed = result.is_err();
        if let Some(window) = weak.upgrade() {
            window.set_audio_error("".into());
            window.set_audio_state(match result {
                Ok(()) => AudioState::Requested,
                Err(AudioError::Muted) => AudioState::Muted,
                Err(error) => {
                    eprintln!("Audio preview failed: {error}");
                    AudioState::Error
                }
            });
            if failed {
                window.set_audio_prayer_index(-1);
                window.invoke_audio_finished();
            }
        }
    });

    let weak = window.as_weak();
    window.on_preview_audio(move || {
        if let Some(main) = weak.upgrade() {
            main.invoke_play_prayer_audio(main.get_sound_prayer_index());
        }
    });

    let weak = window.as_weak();
    let stop_player = player.clone();
    let stop = move || {
        if let Some(main) = weak.upgrade() {
            main.invoke_cancel_pending_alert();
        }
        let mut player = stop_player.borrow_mut();
        player.stop();
        if let Some(window) = weak.upgrade() {
            window.set_audio_prayer_index(-1);
            window.set_audio_state(if player.is_muted() {
                AudioState::Muted
            } else {
                AudioState::Stopped
            });
            window.invoke_audio_finished();
        }
    };
    window.on_stop_audio(stop.clone());
    tray.on_stop_audio(stop);

    let window_weak = window.as_weak();
    let tray_weak = tray.as_weak();
    let toggle = move || {
        let mut player = player.borrow_mut();
        let muted = !player.is_muted();
        player.set_muted(muted);
        if let Some(window) = window_weak.upgrade() {
            window.set_muted(muted);
            window.set_audio_state(if muted {
                AudioState::Muted
            } else {
                AudioState::Ready
            });
        }
        if let Some(tray) = tray_weak.upgrade() {
            tray.set_muted(muted);
        }
        if let Some(window) = window_weak.upgrade() {
            window.invoke_preference_action(4);
        }
    };
    window.on_toggle_mute(toggle.clone());
    tray.on_toggle_mute(toggle);
}
