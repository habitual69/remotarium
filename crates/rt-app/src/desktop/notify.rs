//! Messages from the system, for when the window is not in front.
use notify_rust::Notification;

const ID: &str = "Remotarium";

pub fn system(title: &str, body: &str) {
    let mut n = Notification::new();
    n.appname("Remotarium").summary(title).body(body);
    #[cfg(windows)]
    {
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
