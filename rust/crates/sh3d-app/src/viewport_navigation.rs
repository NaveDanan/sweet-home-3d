//! Frame-paced navigation for held keys, independent of OS key-repeat delay.

use eframe::egui::{InputState, Key};
use sh3d_command::{ObserverCameraController, TopCameraController, TopCameraPan};
use sh3d_core::{CameraKind, Home};

pub fn apply_keyboard(
    home: &mut Home,
    input: &InputState,
    top_pan: &mut TopCameraPan,
    centered_on_selection: bool,
) -> bool {
    if !input.focused || input.modifiers.ctrl || input.modifiers.command {
        return false;
    }
    // A press and release can both arrive between frames. Retain that tap, but
    // count repeated key events only once and stop immediately on release.
    let active = |key| input.key_down(key) || input.key_pressed(key);
    let axis =
        |positive: bool, negative: bool| i32::from(positive) as f32 - i32::from(negative) as f32;
    let forward = axis(
        active(Key::ArrowUp) || active(Key::W),
        active(Key::ArrowDown) || active(Key::S),
    );
    let sideways = if input.modifiers.alt {
        axis(active(Key::ArrowRight), active(Key::ArrowLeft))
    } else {
        0.0
    };
    let yaw = axis(
        active(Key::D) || (!input.modifiers.alt && active(Key::ArrowRight)),
        active(Key::A) || (!input.modifiers.alt && active(Key::ArrowLeft)),
    );
    let pitch = axis(active(Key::PageDown), active(Key::PageUp));
    let elevation = if home.active_camera == CameraKind::Observer {
        axis(
            active(Key::Home) || active(Key::E),
            active(Key::End) || active(Key::Q),
        )
    } else {
        0.0
    };
    if [forward, sideways, yaw, pitch, elevation]
        .iter()
        .all(|value| *value == 0.0)
    {
        return false;
    }
    // Do not leap through the home after a stalled frame, dialog, or breakpoint.
    let seconds = input.stable_dt.clamp(0.0, 0.05);
    let speed = seconds * if input.modifiers.shift { 5.0 } else { 1.0 };
    match home.active_camera {
        CameraKind::Observer => {
            let controller = ObserverCameraController::default();
            controller.move_forward(home, forward * 195.0 * speed);
            controller.move_sideways(home, sideways * 75.0 * speed);
            controller.elevate(home, elevation * 75.0 * speed);
            controller.rotate_yaw(home, yaw * std::f32::consts::FRAC_PI_2 * speed);
            controller.rotate_pitch(home, pitch * std::f32::consts::FRAC_PI_4 * speed);
        }
        CameraKind::Top => {
            let controller = TopCameraController::with_pan(centered_on_selection, *top_pan);
            if forward != 0.0 {
                controller.move_camera(home, forward * 195.0 * speed);
            }
            if yaw != 0.0 {
                controller.rotate_yaw(home, yaw * std::f32::consts::FRAC_PI_2 * speed);
            }
            if pitch != 0.0 {
                controller.rotate_pitch(home, pitch * std::f32::consts::FRAC_PI_4 * speed);
            }
            if sideways != 0.0 {
                *top_pan = controller.pan_from_drag(home, -sideways * 75.0 * speed, 0.0);
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Context, Event, Modifiers, RawInput};

    fn key(pressed: bool, repeat: bool) -> Event {
        Event::Key {
            key: Key::W,
            physical_key: Some(Key::W),
            pressed,
            repeat,
            modifiers: Modifiers::NONE,
        }
    }

    fn frame(ctx: &Context, home: &mut Home, time: f64, events: Vec<Event>) {
        ctx.begin_pass(RawInput {
            time: Some(time),
            events,
            ..Default::default()
        });
        ctx.input(|input| {
            apply_keyboard(home, input, &mut TopCameraPan::default(), false);
        });
        ctx.request_repaint();
        let _ = ctx.end_pass();
    }

    #[test]
    fn held_key_moves_before_os_repeat_and_stops_on_release() {
        let ctx = Context::default();
        let mut home = Home::default();
        home.active_camera = CameraKind::Observer;
        frame(&ctx, &mut home, 0.0, vec![]);
        frame(&ctx, &mut home, 1.0 / 60.0, vec![key(true, false)]);
        let pressed = home.observer_camera.clone();
        for i in 2..=15 {
            frame(&ctx, &mut home, i as f64 / 60.0, vec![]);
        }
        assert!((home.observer_camera.y - pressed.y).abs() > 30.0);
        frame(&ctx, &mut home, 16.0 / 60.0, vec![key(false, false)]);
        let released = home.observer_camera.clone();
        frame(&ctx, &mut home, 17.0 / 60.0, vec![]);
        assert_eq!(home.observer_camera.x, released.x);
        assert_eq!(home.observer_camera.y, released.y);
    }

    #[test]
    fn os_repeat_does_not_add_extra_movement() {
        let run = |repeat| {
            let ctx = Context::default();
            let mut home = Home::default();
            home.active_camera = CameraKind::Observer;
            frame(&ctx, &mut home, 0.0, vec![]);
            frame(&ctx, &mut home, 1.0 / 60.0, vec![key(true, false)]);
            for i in 2..=60 {
                frame(
                    &ctx,
                    &mut home,
                    i as f64 / 60.0,
                    if repeat {
                        vec![key(true, true)]
                    } else {
                        vec![]
                    },
                );
            }
            home.observer_camera
        };
        let held = run(false);
        let repeated = run(true);
        assert_eq!(held.x, repeated.x);
        assert_eq!(held.y, repeated.y);
    }

    #[test]
    fn aerial_keys_orbit_without_moving_the_observer_or_changing_zoom() {
        let ctx = Context::default();
        let mut home = Home::default();
        home.active_camera = CameraKind::Top;
        let original_observer = home.observer_camera.clone();
        let original_yaw = home.top_camera.yaw;
        let controller = TopCameraController::with_pan(false, TopCameraPan::default());
        let distance = controller.distance_to_view_center(&home);
        frame(&ctx, &mut home, 0.0, vec![]);
        let event = Event::Key {
            key: Key::ArrowRight,
            physical_key: Some(Key::ArrowRight),
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        frame(&ctx, &mut home, 1.0 / 60.0, vec![event]);
        for i in 2..=15 {
            frame(&ctx, &mut home, i as f64 / 60.0, vec![]);
        }
        assert!(home.top_camera.yaw > original_yaw + 0.25);
        assert!((controller.distance_to_view_center(&home) - distance).abs() < 0.01);
        assert_eq!(home.observer_camera, original_observer);
    }
}
