//! Messages from the system, for when the window is not in front.
use notify_rust::Notification;

/// `may_register` allows one entry in the person's registry, which gives messages our name.
pub fn system(may_register: bool) -> impl Fn(&str, &str) + Send {
    move |title, body| show(title, body, may_register)
}

fn show(title: &str, body: &str, may_register: bool) {
    let mut n = Notification::new();
    n.appname("Remotarium").summary(title).body(body);
    #[cfg(not(windows))]
    let _ = may_register;
    #[cfg(windows)]
    if may_register {
        const ID: &str = "Remotarium";
        // Without this entry the message would claim to be from PowerShell.
        let key = format!(r"Software\Classes\AppUserModelId\{ID}");
        let known = windows_registry::CURRENT_USER
            .create(key)
            .and_then(|k| k.set_string("DisplayName", "Remotarium"));
        if known.is_ok() {
            n.app_id(ID);
        }
    }
    // Asking the system may take a while. Nothing depends on the answer.
    std::thread::spawn(move || {
        let _ = n.show();
    });
}
