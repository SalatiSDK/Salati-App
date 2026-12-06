use crate::MainWindow;
use slint::ComponentHandle;
pub fn connect(main: &MainWindow) {
    let weak = main.as_weak();
    main.on_startup_action(move |toggle| {
        let Some(main) = weak.upgrade() else {
            return;
        };
        if main.get_startup_busy() {
            return;
        }
        main.set_startup_busy(true);
        let weak = main.as_weak();
        slint::spawn_local(async move {
            let result = if toggle {
                salati::platform::windows::startup::toggle().await
            } else {
                salati::platform::windows::startup::query().await
            };
            if let Some(main) = weak.upgrade() {
                match result {
                    Ok(state) => {
                        main.set_startup_state(state.code());
                        main.set_startup_error("".into());
                    }
                    Err(error) => {
                        main.set_startup_state(7);
                        main.set_startup_error(format!("Startup: {error}").into());
                    }
                }
                main.set_startup_busy(false);
            }
        })
        .expect("Startup action requires the UI event loop");
    });
}
