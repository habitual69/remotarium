//! Messages from the system: what happened, with a picture for its kind, and what to do about it.
use crate::{backend::Tasks, state::Screen};
use rt_core::jobs::JobId;
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, channel},
};

/// What a message is about, which decides its picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Sync,
    Done,
    /// It stays on the screen until the person does something.
    Asks,
    Problem,
}

/// What the person chose by clicking.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Answer {
    Show(Screen),
    /// Shows what a waiting sync would do.
    Question(JobId),
    NotNow(JobId),
    /// About another computer. The number stands for what it means there.
    There(usize),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    pub kind: Kind,
    pub title: String,
    pub body: String,
    /// At most two.
    pub buttons: Vec<(String, Answer)>,
    /// For a click on the message itself.
    pub open: Answer,
    /// The waiting sync that this is about.
    pub about: Option<JobId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum News {
    Show(Message),
    /// This sync no longer waits for an answer.
    Over(JobId),
    /// The app ends, so nobody could react to a click any more.
    Bye,
}

pub type Notify = Box<dyn Fn(News) + Send>;

/// `may_register` allows one entry in the person's registry, which gives messages our name and
/// picture. The pictures are put into `data`, because the system reads them from there.
pub fn system(may_register: bool, data: &Path, tasks: Tasks) -> Notify {
    let (tx, rx) = channel();
    let folder = data.join("notices");
    // Asking the system may take a while. Nothing depends on the answer.
    std::thread::spawn(move || desk::run(&rx, &Pictures(folder), may_register, &tasks));
    Box::new(move |news| {
        let _ = tx.send(news);
    })
}

struct Pictures(PathBuf);

impl Pictures {
    fn of(&self, kind: Kind) -> Option<PathBuf> {
        let (name, bytes): (_, &[u8]) = match kind {
            Kind::Sync => ("sync", include_bytes!("../../assets/notices/sync.png")),
            Kind::Done => ("done", include_bytes!("../../assets/notices/done.png")),
            Kind::Asks => ("asks", include_bytes!("../../assets/notices/asks.png")),
            Kind::Problem => (
                "problem",
                include_bytes!("../../assets/notices/problem.png"),
            ),
        };
        self.file(name, bytes)
    }

    #[cfg(not(target_os = "macos"))]
    fn app(&self) -> Option<PathBuf> {
        self.file("app", include_bytes!("../../../../packaging/icon.png"))
    }

    fn file(&self, name: &str, bytes: &[u8]) -> Option<PathBuf> {
        let path = self.0.join(name).with_extension("png");
        let there = std::fs::metadata(&path).is_ok_and(|m| m.len() == bytes.len() as u64);
        if !there {
            std::fs::create_dir_all(&self.0).ok()?;
            std::fs::write(&path, bytes).ok()?;
        }
        Some(path)
    }
}

/// Messages of a Mac can't be clicked.
#[cfg(not(target_os = "macos"))]
fn answer(tasks: &Tasks, answer: Answer) {
    tasks.send(move |s: &mut crate::state::State| s.answered(answer));
}

#[cfg(windows)]
mod desk {
    use super::*;
    use std::collections::VecDeque;
    use windows::{
        Data::Xml::Dom::XmlDocument,
        Foundation::TypedEventHandler,
        UI::Notifications::{
            ToastActivatedEventArgs, ToastNotification, ToastNotificationManager as Manager,
        },
        core::{HSTRING, IInspectable, Interface, Result},
    };

    const NAME: &str = "Remotarium";
    /// Windows never looks again for the picture of a name it knows, and 0.1.0 used `NAME`
    /// without one.
    const ID: &str = "Remotarium.Desktop";
    const KNOWN: &str = r"Software\Classes\AppUserModelId";
    /// Every Windows has it. Without an entry of our own, only a known program may say anything.
    const POWERSHELL: &str =
        r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\WindowsPowerShell\v1.0\powershell.exe";

    fn register(picture: Option<PathBuf>) -> bool {
        let _ = windows_registry::CURRENT_USER.remove_tree(format!(r"{KNOWN}\{NAME}"));
        let key = format!(r"{KNOWN}\{ID}");
        let known = windows_registry::CURRENT_USER.create(key).and_then(|k| {
            if let Some(p) = picture {
                k.set_string("IconUri", p.to_string_lossy().as_ref())?;
            }
            k.set_string("DisplayName", NAME)
        });
        known.is_ok()
    }

    pub fn run(news: &Receiver<News>, pictures: &Pictures, may_register: bool, tasks: &Tasks) {
        let ours = may_register && register(pictures.app());
        let id = HSTRING::from(if ours { ID } else { POWERSHELL });
        let clear = || {
            let all = Manager::History()?;
            all.RemoveGroupWithId(&HSTRING::from(ID), &id)
        };
        // Those of the last time lead nowhere.
        let _: Result<()> = clear();
        // A click is only heard while the message is held.
        let mut held = VecDeque::new();
        for n in news {
            match n {
                News::Show(m) => {
                    if let Ok(toast) = show(&m, &id, pictures, tasks) {
                        held.push_front((m.about, toast));
                        // A question has to be heard, however long it waits.
                        let mut others = 0;
                        held.retain(|(about, _)| {
                            others += usize::from(about.is_none());
                            about.is_some() || others <= 30
                        });
                    }
                }
                News::Over(job) => {
                    held.retain(|(about, _)| *about != Some(job));
                    let _ = remove(job, &id);
                }
                News::Bye => {
                    let _ = clear();
                }
            }
        }
    }

    fn tag(job: JobId) -> HSTRING {
        HSTRING::from(format!("job-{job}"))
    }

    fn remove(job: JobId, id: &HSTRING) -> Result<()> {
        let all = Manager::History()?;
        all.RemoveGroupedTagWithId(&tag(job), &HSTRING::from(ID), id)
    }

    fn show(
        m: &Message,
        id: &HSTRING,
        pictures: &Pictures,
        tasks: &Tasks,
    ) -> Result<ToastNotification> {
        let xml = XmlDocument::new()?;
        xml.LoadXml(&HSTRING::from(text(m, pictures.of(m.kind).as_deref())))?;
        let toast = ToastNotification::CreateToastNotification(&xml)?;
        toast.SetGroup(&HSTRING::from(ID))?;
        if let Some(job) = m.about {
            toast.SetTag(&tag(job))?;
        }
        let (tasks, m) = (tasks.clone(), m.clone());
        toast.Activated(&TypedEventHandler::<_, IInspectable>::new(
            move |_, args| {
                let args = args.as_ref().map(|a| a.cast::<ToastActivatedEventArgs>());
                let which = match args {
                    Some(Ok(a)) => a.Arguments()?.to_string(),
                    _ => String::new(),
                };
                let button = which.parse().ok().and_then(|i: usize| m.buttons.get(i));
                answer(&tasks, button.map_or(m.open, |b| b.1));
                Ok(())
            },
        ))?;
        Manager::CreateToastNotifierWithId(id)?.Show(&toast)?;
        Ok(toast)
    }

    /// See "Toast schema" in the Windows documentation.
    pub(super) fn text(m: &Message, picture: Option<&Path>) -> String {
        let mut out = String::from("<toast launch=\"open\"");
        if m.kind == Kind::Asks {
            out.push_str(" scenario=\"reminder\"");
        }
        out.push_str("><visual><binding template=\"ToastGeneric\">");
        if let Some(p) = picture {
            let p = safe(&p.to_string_lossy());
            out.push_str(&format!(
                "<image placement=\"appLogoOverride\" src=\"{p}\"/>"
            ));
        }
        for line in [&m.title, &m.body] {
            if !line.is_empty() {
                out.push_str(&format!("<text>{}</text>", safe(line)));
            }
        }
        out.push_str("</binding></visual>");
        if !m.buttons.is_empty() {
            out.push_str("<actions>");
            for (i, (name, _)) in m.buttons.iter().enumerate() {
                let name = safe(name);
                out.push_str(&format!("<action content=\"{name}\" arguments=\"{i}\"/>"));
            }
            out.push_str("</actions>");
        }
        out + "</toast>"
    }

    /// Names of files may hold anything, and one sign that XML forbids would lose the message.
    fn safe(text: &str) -> String {
        let mut out = String::new();
        for c in text.chars() {
            match c {
                '&' => out.push_str("&amp;"),
                '<' => out.push_str("&lt;"),
                '>' => out.push_str("&gt;"),
                '"' => out.push_str("&quot;"),
                '\n' => out.push(c),
                c if c.is_control() || matches!(c, '\u{fffe}' | '\u{ffff}') => out.push(' '),
                c => out.push(c),
            }
        }
        out
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod desk {
    use super::*;
    use notify_rust::{Notification, Timeout, Urgency};

    pub fn run(news: &Receiver<News>, pictures: &Pictures, _: bool, tasks: &Tasks) {
        for n in news {
            let News::Show(m) = n else { continue };
            let mut n = Notification::new();
            n.appname("Remotarium").summary(&m.title).body(&m.body);
            if let Some(p) = pictures.app() {
                n.icon(&p.to_string_lossy());
            }
            if let Some(p) = pictures.of(m.kind) {
                n.image_path(&p.to_string_lossy());
            }
            // Its buttons depend on the desktop. Not every one shows them.
            n.action("default", "Open");
            for (i, (name, _)) in m.buttons.iter().enumerate() {
                n.action(&i.to_string(), name);
            }
            if m.kind == Kind::Asks {
                n.urgency(Urgency::Critical).timeout(Timeout::Never);
            }
            let tasks = tasks.clone();
            // One waits for the answer to each message.
            std::thread::spawn(move || {
                let Ok(shown) = n.show() else { return };
                shown.wait_for_action(|action| match action {
                    "default" => answer(&tasks, m.open),
                    other => {
                        let button = other.parse().ok().and_then(|i: usize| m.buttons.get(i));
                        if let Some((_, a)) = button {
                            answer(&tasks, *a);
                        }
                    }
                });
            });
        }
    }
}

#[cfg(target_os = "macos")]
mod desk {
    use super::*;
    use notify_rust::Notification;

    /// It shows the picture of the app. Clicks are not told.
    pub fn run(news: &Receiver<News>, pictures: &Pictures, _: bool, _: &Tasks) {
        for n in news {
            let News::Show(m) = n else { continue };
            let mut n = Notification::new();
            n.appname("Remotarium").summary(&m.title).body(&m.body);
            if let Some(p) = pictures.of(m.kind) {
                n.image_path(&p.to_string_lossy());
            }
            std::thread::spawn(move || {
                let _ = n.show();
            });
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use windows::{Data::Xml::Dom::XmlDocument, core::HSTRING};

    #[test]
    fn any_name_makes_a_message_that_windows_can_read() {
        let m = Message {
            kind: Kind::Asks,
            title: "Fish & <chips> \"now\" is waiting".into(),
            body: "1 deleted\nin D:\\a\u{1}b".into(),
            buttons: vec![
                ("See changes".into(), Answer::Question(3)),
                ("Not now".into(), Answer::NotNow(3)),
            ],
            open: Answer::Question(3),
            about: Some(3),
        };
        let text = desk::text(&m, Some(Path::new(r"C:\Tom & Ann\asks.png")));
        let xml = XmlDocument::new().unwrap();
        xml.LoadXml(&HSTRING::from(&text)).expect(&text);
        let root = xml.DocumentElement().unwrap();
        assert_eq!(
            root.InnerText().unwrap(),
            format!("{}{}", m.title, "1 deleted\nin D:\\a b")
        );
        let kind = root.GetAttribute(&HSTRING::from("scenario")).unwrap();
        assert_eq!(kind, "reminder");
        let actions = xml.GetElementsByTagName(&HSTRING::from("action")).unwrap();
        assert_eq!(actions.Length().unwrap(), 2);
    }

    #[test]
    fn pictures_are_written_once_and_repaired() {
        let dir = tempfile::tempdir().unwrap();
        let p = Pictures(dir.path().join("notices"));
        let path = p.of(Kind::Done).unwrap();
        std::fs::write(&path, "broken").unwrap();
        assert_eq!(p.of(Kind::Done), Some(path.clone()));
        assert!(std::fs::read(path).unwrap().starts_with(b"\x89PNG"));
    }
}
