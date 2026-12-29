use crate::{MainWindow, PrayerRow, SalatiTray};
use salati::{
    application::{self, Action, Command, Update, Worker},
    platform::windows::audio::SoundPlayer,
    scheduler::Outcome,
    services::alert_placement::{AlertPosition, AlertScreen},
    settings::{Digits, HourCycle, Language},
};
use slint::{ComponentHandle, Model, VecModel};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

pub fn connect(
    main: &MainWindow,
    tray: &SalatiTray,
    player: Rc<RefCell<SoundPlayer>>,
    directory: std::path::PathBuf,
    profile: bool,
    calculated: bool,
) -> Worker {
    super::support::connect(main, directory.clone());
    main.set_development_mode(!calculated && application::demo_available());
    // Retain model identity. Replacing a complete model during a pointer gesture
    // destroys delegates and can lose the first click/focus in a settings row.
    let sounds_model = Rc::new(VecModel::from(vec![
        salati::services::sounds::SoundChoice::default().index()
            as i32;
        5
    ]));
    let levels_model = Rc::new(VecModel::from(vec![70; 5]));
    let iqamas_model = Rc::new(VecModel::from(vec![20, 15, 15, 10, 15]));
    let alerts_model = Rc::new(VecModel::from(vec![true; 5]));
    main.set_sound_choices(sounds_model.clone().into());
    main.set_prayer_volumes(levels_model.clone().into());
    main.set_iqamas(iqamas_model.clone().into());
    main.set_alerts(alerts_model.clone().into());
    let frame_sounds = sounds_model.clone();
    let frame_levels = levels_model.clone();
    let frame_iqamas = iqamas_model.clone();
    let frame_alerts = alerts_model.clone();
    let generation = Rc::new(Cell::new(0_u64));
    let actions = Rc::new(Cell::new(0_u64));
    let acknowledged = Rc::new(Cell::new(0_u64));
    let invalidating_barrier = Rc::new(Cell::new(0_u64));
    let weak = main.as_weak();
    let tray_weak = tray.as_weak();
    let update_weak = weak.clone();
    let (updates_tx, updates_rx) = std::sync::mpsc::channel::<Update>();
    let publish = move |update| {
        let _ = updates_tx.send(update);
        let weak = update_weak.clone();
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(main) = weak.upgrade() {
                main.invoke_runtime_update();
            }
        });
    };
    let worker = if calculated {
        application::spawn_calculated(directory, publish)
    } else {
        application::spawn(directory, publish)
    };
    let completion_sender = worker.sender.clone();
    let current_generation = generation.clone();
    let sent = actions.clone();
    let ack = acknowledged.clone();
    let barrier = invalidating_barrier.clone();
    let visibility_sender = worker.sender.clone();
    let last_visibility = Cell::new(None);
    let city_language = Cell::new(None);
    let shortcuts = Rc::new(super::hotkeys::Controller::default());
    let frame_shortcuts = shortcuts.clone();
    main.on_runtime_update(move || {
        while let Ok(update) = updates_rx.try_recv() {
            let Some(main) = weak.upgrade() else { return };
            match update {
                Update::Frame(frame) => {
                    if profile {
                        use slint::winit_030::WinitWindowAccessor;
                        let visible = main.window().is_visible()
                            || main
                                .window()
                                .with_winit_window(|native| native.is_visible().unwrap_or(true))
                                .unwrap_or(false);
                        if last_visibility.replace(Some(visible)) != Some(visible) {
                            let _ = visibility_sender.send(Command::ProfileVisibility(visible));
                        }
                    }
                    if frame.processed_actions < sent.get() {
                        continue;
                    }
                    ack.set(frame.processed_actions);
                    current_generation.set(frame.generation);
                    let arabic = frame.settings.language == Language::Arabic;
                    main.set_arabic(arabic);
                    main.set_development_mode(frame.data_mock);
                    main.set_source_label(frame.source_label.into());
                    main.set_data_detail(frame.data_detail.into());
                    main.set_muted(frame.effective_muted);
                    main.set_minimize_to_tray(frame.settings.minimize_to_tray);
                    main.set_auto_update_check(frame.settings.auto_update_check);
                    frame_shortcuts.sync(&main, &frame.settings.hotkeys);
                    main.set_audio_output_id(
                        frame.settings.audio_output.as_deref().unwrap_or("").into(),
                    );
                    super::audio::sync_output_name(&main);
                    main.set_sound_shared(frame.settings.sound_is_shared());
                    main.set_alert_position(frame.settings.alert_position.index() as i32);
                    if main.get_alert_screen() != frame.settings.alert_screen.id() {
                        main.set_alert_screen(frame.settings.alert_screen.id().into());
                    }
                    player
                        .borrow_mut()
                        .set_output(frame.settings.audio_output.clone());
                    if !main.get_volume_editing() {
                        let volume = frame
                            .settings
                            .prayer_volume(main.get_sound_prayer_index().clamp(0, 4) as usize);
                        main.set_audio_volume(i32::from(volume));
                        let sounding = main.get_audio_prayer_index();
                        if (0..5).contains(&sounding) {
                            player
                                .borrow_mut()
                                .set_volume(frame.settings.prayer_volume(sounding as usize));
                        }
                    }
                    for i in 0..5 {
                        let sound = frame.settings.prayer_sound(i).index() as i32;
                        if frame_sounds.row_data(i) != Some(sound) {
                            frame_sounds.set_row_data(i, sound);
                        }
                        let level = i32::from(frame.settings.prayer_volume(i));
                        if frame_levels.row_data(i) != Some(level) {
                            frame_levels.set_row_data(i, level);
                        }
                    }
                    player.borrow_mut().set_muted(frame.effective_muted);
                    let sounding = main.get_audio_prayer_index();
                    if (0..5).contains(&sounding)
                        && !frame.settings.prayer_alerts[sounding as usize]
                    {
                        main.invoke_stop_audio();
                    }

                    main.set_mute_until_label(frame.mute_until_label.into());
                    let (major, seconds) = frame
                        .countdown
                        .rsplit_once(':')
                        .unwrap_or((&frame.countdown, "--"));
                    main.set_countdown_major(major.into());
                    main.set_countdown_seconds(seconds.into());
                    main.set_countdown(frame.countdown.into());
                    main.set_selected_time(frame.selected_time);
                    main.set_motif(frame.motif);
                    // Legacy preference is read for compatibility; Windows motion policy is automatic.
                    main.set_reduce_motion(false);
                    if (0..3).any(|i| {
                        main.get_extra_times().row_data(i) != Some(frame.settings.extra_times[i])
                    }) {
                        main.set_extra_times(
                            Rc::new(VecModel::from(frame.settings.extra_times.to_vec())).into(),
                        );
                    }
                    if !main.window().is_visible() {
                        main.set_motion_active(false);
                    }
                    main.set_state_label(frame.state.into());
                    main.set_date_label(frame.date.into());
                    main.set_hijri_label(frame.hijri.into());
                    main.set_hijri_offset(i32::from(frame.hijri_offset));
                    main.set_status(frame.status.into());
                    main.set_simulation(frame.simulation);
                    main.set_browsing(frame.browsing);
                    main.set_viewing_today(frame.viewing_today);
                    main.set_settings_writable(frame.settings_writable);
                    main.set_ledger_healthy(frame.ledger_healthy);
                    main.set_diagnostics_healthy(frame.diagnostics_healthy);
                    main.set_onboarding_complete(frame.onboarding_complete);
                    let color = |rgb: u32| {
                        slint::Color::from_rgb_u8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
                    };
                    main.set_palette_background(color(frame.palette.background));
                    main.set_palette_foreground(color(frame.palette.foreground));
                    main.set_palette_muted(color(frame.palette.muted));
                    main.set_palette_accent(color(frame.palette.accent));
                    // Set the shared control skin in the same frame as the palette.
                    // Slint `changed` handlers run later and only on a difference, which
                    // could leave controls on a previous period's colours.
                    let skin = main.global::<crate::Skin>();
                    let background = color(frame.palette.background);
                    skin.set_foreground(color(frame.palette.foreground));
                    skin.set_muted(color(frame.palette.muted));
                    skin.set_accent(color(frame.palette.accent));
                    skin.set_panel(background.brighter(0.14));
                    skin.set_selection(background.brighter(0.28));
                    main.set_theme_label(
                        if arabic {
                            "حسب الصلاة"
                        } else {
                            "By prayer"
                        }
                        .into(),
                    );
                    let region =
                        salati::awqaf::region(&frame.settings.location_id).expect("Validated city");
                    if city_language.replace(Some(arabic)) != Some(arabic) {
                        main.set_city_names(
                            Rc::new(VecModel::from(
                                salati::awqaf::REGIONS
                                    .iter()
                                    .map(|r| {
                                        slint::SharedString::from(if arabic { r.ar } else { r.en })
                                    })
                                    .collect::<Vec<_>>(),
                            ))
                            .into(),
                        );
                    }
                    main.set_location_index(
                        salati::awqaf::REGIONS
                            .iter()
                            .position(|r| r.id == region.id)
                            .unwrap_or(0) as i32,
                    );
                    main.set_location_label(
                        format!(
                            "{}{}",
                            if arabic { region.ar } else { region.en },
                            if frame.data_mock { " · Mock" } else { "" }
                        )
                        .into(),
                    );
                    main.set_digits_label(
                        if frame.settings.digits == Digits::Latin {
                            "0123"
                        } else {
                            "٠١٢٣"
                        }
                        .into(),
                    );
                    main.set_clock_label(
                        if frame.settings.hour_cycle == HourCycle::H12 {
                            "12h"
                        } else {
                            "24h"
                        }
                        .into(),
                    );
                    let current_rows = main.get_rows();
                    let changed = current_rows.row_count() != frame.rows.len()
                        || frame.rows.iter().enumerate().any(|(i, row)| {
                            current_rows.row_data(i).is_none_or(|current| {
                                current.id != i32::from(row.id)
                                    || current.name.as_str() != row.name
                                    || current.time.as_str() != row.time
                                    || current.active != row.active
                                    || current.next != row.next
                            })
                        });
                    if changed {
                        main.set_rows(
                            Rc::new(VecModel::from(
                                frame
                                    .rows
                                    .into_iter()
                                    .map(|row| PrayerRow {
                                        id: i32::from(row.id),
                                        name: row.name.into(),
                                        time: row.time.into(),
                                        active: row.active,
                                        next: row.next,
                                    })
                                    .collect::<Vec<_>>(),
                            ))
                            .into(),
                        );
                    }
                    for i in 0..5 {
                        let iqama = i32::from(frame.settings.iqama_minutes[i]);
                        if frame_iqamas.row_data(i) != Some(iqama) {
                            frame_iqamas.set_row_data(i, iqama);
                        }
                        let enabled = frame.settings.prayer_alerts[i];
                        if frame_alerts.row_data(i) != Some(enabled) {
                            frame_alerts.set_row_data(i, enabled);
                        }
                    }
                    if let Some(tray) = tray_weak.upgrade() {
                        tray.set_arabic(arabic);
                        tray.set_muted(frame.effective_muted);
                        tray.set_playing(main.get_audio_state() == crate::AudioState::Requested);
                    }
                }
                Update::Delivery(record, generation) => {
                    let mut audio = Outcome::Skipped;
                    // A pending mandatory Store update stops Salati: the prayer is
                    // neither shown nor played.
                    let visual = if main.get_update_required() {
                        Outcome::Skipped
                    } else if current_generation.get() == generation && ack.get() >= barrier.get() {
                        let arabic = main.get_arabic();
                        let name = application::prayer_name(record.id.prayer, arabic);
                        let palette = salati::theme::for_event(record.id.prayer);
                        let color = |rgb: u32| {
                            slint::Color::from_rgb_u8(
                                (rgb >> 16) as u8,
                                (rgb >> 8) as u8,
                                rgb as u8,
                            )
                        };
                        let index =
                            record.id.prayer.prayer_index().expect("Prayer delivery") as i32;
                        let play = record.audio == Outcome::Reserved
                            && !main.get_muted()
                            && main
                                .get_prayer_volumes()
                                .row_data(index as usize)
                                .unwrap_or(0)
                                > 0
                            && main.get_alerts().row_data(index as usize) == Some(true);
                        let accepted = main.invoke_scheduled_alert(
                            if main.get_development_mode() {
                                if arabic {
                                    format!("تجربة موعد {name}")
                                } else {
                                    format!("Demo {name} time")
                                }
                            } else if arabic {
                                format!("حان وقت {name}")
                            } else {
                                format!("{name} time")
                            }
                            .into(),
                            color(palette.background),
                            color(palette.foreground),
                            color(palette.muted),
                            color(palette.accent),
                            application::motif_for(application::kind_id(record.id.prayer)),
                            index,
                            play,
                        );
                        if play {
                            audio = if accepted {
                                Outcome::Requested
                            } else {
                                Outcome::Failed
                            };
                        }
                        if accepted {
                            Outcome::Requested
                        } else {
                            Outcome::Failed
                        }
                    } else {
                        Outcome::Skipped
                    };
                    let _ = completion_sender.send(Command::Completed(record, visual, audio));
                }
            }
        }
    });
    let sender = worker.sender.clone();
    let sent = actions.clone();
    let send = move |action: Action| {
        let invalidates = action.invalidates_delivery();
        if sender.send(Command::Action(action)).is_ok() {
            sent.set(sent.get() + 1);
            if invalidates {
                invalidating_barrier.set(sent.get());
            }
        }
    };
    let action_send = send.clone();
    let mute_weak = main.as_weak();
    main.on_preference_action(move |index| {
        let action = match index {
            0 => Action::Language,
            1 => Action::Digits,
            2 => Action::HourCycle,
            3 => Action::Location,
            4 => Action::Mute(mute_weak.upgrade().is_some_and(|main| main.get_muted())),
            5 => Action::Simulate,
            6 => Action::EndSimulation,
            7 => Action::Today,
            8 => Action::Browse(-1),
            9 => Action::Browse(1),
            12 => Action::CompleteOnboarding,
            13 => Action::MuteForThirtyMinutes,
            19 => Action::RefreshCalendar,
            20 => Action::RetryStorage,
            _ => Action::Refresh,
        };
        action_send(action);
    });
    let select_send = send.clone();
    main.on_select_time(move |id| {
        if (0..8).contains(&id) {
            select_send(Action::SelectTime(id as u8));
        }
    });
    let extra_send = send.clone();
    main.on_set_extra_time(move |index, show| {
        if (0..3).contains(&index) {
            extra_send(Action::ExtraTime(index as usize, show));
        }
    });
    let reduce_send = send.clone();
    main.on_set_reduce_motion(move |reduce| reduce_send(Action::ReduceMotion(reduce)));
    let location_send = send.clone();
    main.on_select_location(move |index| {
        if index >= 0 && (index as usize) < salati::awqaf::REGIONS.len() {
            location_send(Action::LocationIndex(index as usize));
        }
    });
    let share_send = send.clone();
    main.on_set_sound_shared(move |shared| share_send(Action::ShareSound(shared)));
    let shared_sound_send = send.clone();
    let shared_sounds = sounds_model.clone();
    main.on_set_shared_sound(move |choice| {
        if let Some(sound) = usize::try_from(choice)
            .ok()
            .and_then(|i| salati::services::sounds::SoundChoice::ALL.get(i))
        {
            (0..5).for_each(|i| shared_sounds.set_row_data(i, choice));
            shared_sound_send(Action::SharedSound(*sound));
        }
    });
    let shared_volume_send = send.clone();
    let shared_levels = levels_model.clone();
    main.on_set_shared_volume(move |volume| {
        if (0..=100).contains(&volume) {
            (0..5).for_each(|i| shared_levels.set_row_data(i, volume));
            shared_volume_send(Action::SharedVolume(volume as u8));
        }
    });
    let position_send = send.clone();
    let position_weak = main.as_weak();
    main.on_set_alert_position(move |index| {
        if let Some(position) = AlertPosition::from_index(index)
            && let Some(main) = position_weak.upgrade()
        {
            main.set_alert_position(index);
            position_send(Action::AlertPosition(position));
        }
    });
    let screen_send = send.clone();
    let screen_weak = main.as_weak();
    main.on_set_alert_screen(move |id| {
        let screen = AlertScreen::from(id.to_string());
        if screen.is_valid()
            && let Some(main) = screen_weak.upgrade()
        {
            main.set_alert_screen(id);
            main.invoke_refresh_displays();
            screen_send(Action::AlertScreen(screen));
        }
    });
    let sound_send = send.clone();
    main.on_set_sound(move |prayer, choice| {
        if (0..5).contains(&prayer)
            && let Some(sound) = salati::services::sounds::SoundChoice::ALL.get(choice as usize)
        {
            sounds_model.set_row_data(prayer as usize, choice);
            sound_send(Action::Sound(prayer as usize, *sound));
        }
    });
    let volume_send = send.clone();
    main.on_set_volume(move |volume| {
        if (0..=100).contains(&volume) {
            volume_send(Action::Volume(volume as u8));
        }
    });
    let prayer_volume_send = send.clone();
    main.on_set_prayer_volume(move |prayer, volume| {
        if (0..5).contains(&prayer) && (0..=100).contains(&volume) {
            levels_model.set_row_data(prayer as usize, volume);
            prayer_volume_send(Action::PrayerVolume(prayer as usize, volume as u8));
        }
    });
    let output_send = send.clone();
    main.on_set_output(move |id| {
        output_send(Action::AudioOutput(
            (!id.is_empty()).then(|| id.to_string()),
        ))
    });
    super::hotkeys::connect(main, shortcuts, send.clone());
    let minimize_send = send.clone();
    main.on_set_minimize_to_tray(move |value| minimize_send(Action::MinimizeToTray(value)));
    let update_check_send = send.clone();
    main.on_set_auto_update_check(move |value| update_check_send(Action::AutoUpdateCheck(value)));
    main.on_valid_iqama_input(|text| application::parse_iqama_input(&text).is_some());
    let text_iqama_send = send.clone();
    let text_iqamas = iqamas_model.clone();
    main.on_set_iqama_text(move |index, text| {
        if (0..5).contains(&index)
            && let Some(value) = application::parse_iqama_input(&text)
        {
            text_iqamas.set_row_data(index as usize, i32::from(value));
            text_iqama_send(Action::Iqama(index as usize, value));
        }
    });
    let iqama_send = send.clone();
    main.on_set_iqama(move |index, value| {
        if (0..5).contains(&index) && (0..=50).contains(&value) {
            iqamas_model.set_row_data(index as usize, value);
            iqama_send(Action::Iqama(index as usize, value as u16));
        }
    });
    let alert_send = send.clone();
    main.on_set_prayer_enabled(move |index, value| {
        if (0..5).contains(&index) {
            alerts_model.set_row_data(index as usize, value);
            alert_send(Action::Alert(index as usize, value));
        }
    });
    main.on_language_changed(move |_| send(Action::Language));
    let sender = worker.sender.clone();
    let sent = actions;
    main.on_set_hijri_offset(move |offset| {
        if (-2..=2).contains(&offset)
            && sender
                .send(Command::Action(Action::Hijri(offset as i8)))
                .is_ok()
        {
            sent.set(sent.get() + 1);
        }
    });
    worker
}
