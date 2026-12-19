use super::run_exit_callback;
use dioxus::desktop::tao::event::Event;
use std::cell::Cell;

#[test]
fn desktop_exit_callback_runs_only_when_event_loop_ends() {
    let called = Cell::new(0);
    let mut callback = Some(|| called.set(called.get() + 1));

    run_exit_callback(&Event::<()>::MainEventsCleared, &mut callback);
    assert_eq!(called.get(), 0);

    run_exit_callback(&Event::<()>::LoopDestroyed, &mut callback);
    assert_eq!(called.get(), 1);

    run_exit_callback(&Event::<()>::LoopDestroyed, &mut callback);
    assert_eq!(called.get(), 1);
}
