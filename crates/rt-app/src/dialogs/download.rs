//! The form for downloads, and for what a download needs from the person.
use super::{Done, buttons, choose, title, transfer::scrolled};
use crate::{
    folders::Folders,
    format,
    screens::shell::primary_button,
    state::sentence,
    theme::{FIELD, RADIUS, Tokens, regular, semibold},
    widgets::{
        glass::{check, divide, switch},
        option_form::{dropdown, error_text, input, named},
        place_field::{Want, place, written},
    },
};
use eframe::egui::{
    Align, CollapsingHeader, Frame, Label, Layout, Margin, RichText, ScrollArea, TextEdit, Ui, vec2,
};
use egui_phosphor::regular as icon;
use rt_core::{
    downloads::{
        Download, DownloadId, New, Part, Source, Stage,
        browser::{AGENTS, Browser},
        look::{self, LookError},
    },
    location::Location,
};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

/// Until someone has stopped typing.
const PAUSE: Duration = Duration::from_millis(700);
/// More links than this are not looked at before they start.
const MOST: usize = 30;

/// What a link leads to.
#[derive(Debug, Clone)]
pub enum Seen {
    Asking,
    /// The name of a file and its size, if the server told.
    Known(Result<(String, Option<i64>), LookError>),
}

pub struct Form {
    /// The download that needs help. `None` for new ones.
    pub id: Option<DownloadId>,
    /// Why it does.
    why: String,
    /// One in each line.
    pub links: String,
    /// A torrent file that was opened, instead of links.
    pub torrent: Option<(Source, String, Vec<Part>)>,
    pub to: String,
    pub direct: bool,
    choose: bool,
    pub browser: Browser,
    own_agent: bool,
    headers: String,
    /// Opens the part about browsers once.
    unfold: bool,
    /// It is open, or about to be without anyone asking for it.
    unfolded: bool,
    pub found: HashMap<String, Seen>,
    /// Goes up when earlier answers no longer count.
    pub turn: u32,
    changed: Instant,
    pub error: Option<String>,
    /// There is no aria2, and whether Remotarium can fetch it.
    pub lacks: Option<bool>,
    /// aria2 goes around the proxy when it talks to others who have a torrent.
    pub proxy: bool,
}

impl Form {
    pub fn new(to: Option<&Location>, agent: String) -> Self {
        Self {
            id: None,
            why: String::new(),
            links: String::new(),
            torrent: None,
            to: to.map(written).unwrap_or_default(),
            direct: false,
            choose: true,
            own_agent: is_own(&agent),
            browser: Browser {
                agent,
                ..Browser::default()
            },
            headers: String::new(),
            unfold: false,
            unfolded: false,
            found: HashMap::new(),
            turn: 0,
            changed: Instant::now(),
            error: None,
            lacks: None,
            proxy: false,
        }
    }

    /// For a download whose server refused it.
    pub fn help(d: &Download) -> Self {
        let link = match &d.source {
            Source::Link(l) => l.clone(),
            _ => String::new(),
        };
        let lines = d.browser.headers.iter().map(|(n, v)| format!("{n}: {v}"));
        Self {
            id: Some(d.id),
            why: d.error.clone().unwrap_or_default(),
            links: link,
            headers: lines.collect::<Vec<_>>().join("\n"),
            own_agent: is_own(&d.browser.agent),
            browser: d.browser.clone(),
            unfold: true,
            unfolded: true,
            ..Self::new(None, String::new())
        }
    }

    fn lines(&self) -> impl Iterator<Item = &str> {
        let lines = self.links.lines().map(str::trim);
        lines.filter(|l| !l.is_empty())
    }

    fn all_of_browser(&self) -> Browser {
        Browser {
            headers: Browser::headers_from(&self.headers),
            ..self.browser.clone()
        }
    }

    /// Web links that nobody has looked at yet, once the typing has stopped. `Err` is how long
    /// to wait.
    pub fn unknown(&mut self) -> Result<Vec<(String, String, Browser)>, Duration> {
        let left = PAUSE.saturating_sub(self.changed.elapsed());
        let browser = self.all_of_browser();
        let lines = self.lines().take(MOST);
        let new = lines.filter(|l| !self.found.contains_key(*l));
        let new = new.filter_map(|line| {
            let mut browser = browser.clone();
            match Source::read(line, &mut browser) {
                Ok(Source::Link(url)) if url.starts_with("http") => {
                    Some((line.to_owned(), url, browser))
                }
                _ => None,
            }
        });
        let new: Vec<_> = new.collect();
        if new.is_empty() || browser.problem().is_some() || self.id.is_some() {
            return Ok(vec![]);
        }
        if !left.is_zero() {
            return Err(left);
        }
        for (line, ..) in &new {
            self.found.insert(line.clone(), Seen::Asking);
        }
        Ok(new)
    }

    /// All downloads that are filled in.
    pub fn finish(&self) -> Result<Vec<New>, String> {
        let to = Location::parse(&self.to).ok_or(
            "Save to must be a remote with a folder, such as gdrive:Films, or a full path on this computer.",
        )?;
        let new = |source, browser| New {
            source,
            to: to.clone(),
            browser,
            direct: false,
            choose: self.choose,
            name: None,
            size: None,
            files: vec![],
        };
        if let Some((source, name, files)) = &self.torrent {
            if files.iter().all(|f| !f.take) {
                return Err("Choose at least one file.".into());
            }
            return Ok(vec![New {
                name: Some(name.clone()),
                size: Some(files.iter().filter(|f| f.take).map(|f| f.size).sum()),
                files: files.clone(),
                ..new(source.clone(), Browser::default())
            }]);
        }
        let given = self.all_of_browser();
        if let Some(p) = given.problem() {
            return Err(p.into());
        }
        let mut all = vec![];
        for (i, line) in self.lines().enumerate() {
            let mut browser = given.clone();
            let read = Source::read(line, &mut browser);
            let source = read.map_err(|e| match self.lines().count() {
                1 => sentence(&e),
                _ => format!("Line {}: {}", i + 1, sentence(&e)),
            })?;
            let web = matches!(&source, Source::Link(u) if u.starts_with("http"));
            let found = match self.found.get(line) {
                Some(Seen::Known(Ok(f))) => Some(f),
                _ => None,
            };
            all.push(New {
                direct: self.direct && web,
                name: found.map(|f| f.0.clone()),
                size: found.and_then(|f| f.1),
                ..new(source, browser)
            });
        }
        if all.is_empty() {
            return Err("Paste a link first.".into());
        }
        // Whoever runs one of the sites could use what was meant for another.
        if given.has_secrets() && self.hosts() > 1 {
            let why =
                "Cookies and sign-ins belong to one site. Add the links to other sites separately.";
            return Err(why.into());
        }
        Ok(all)
    }

    fn hosts(&self) -> usize {
        let hosts = self.lines().filter_map(|l| look::address(l).ok());
        let mut hosts: Vec<_> = hosts
            .filter_map(|u| u.host_str().map(str::to_owned))
            .collect();
        hosts.sort();
        hosts.dedup();
        hosts.len()
    }

    /// The link and the browser of a download that needs help.
    pub fn helped(&self) -> Result<(String, Browser), String> {
        let mut browser = self.all_of_browser();
        if let Some(p) = browser.problem() {
            return Err(p.into());
        }
        match Source::read(&self.links, &mut browser) {
            Ok(Source::Link(url)) => Ok((url, browser)),
            Ok(_) => Err("Paste the link of the file.".into()),
            Err(e) => Err(sentence(&e)),
        }
    }

    fn renew(&mut self) {
        self.found.clear();
        self.turn += 1;
        self.changed = Instant::now();
        self.error = None;
    }

    /// What a browser copied fills in the whole form.
    fn take_curl(&mut self) {
        if !self.links.trim_start().starts_with("curl ") {
            return;
        }
        match Browser::from_curl(&self.links) {
            Ok((url, browser)) => {
                let lines = browser.headers.iter().map(|(n, v)| format!("{n}: {v}"));
                self.headers = lines.collect::<Vec<_>>().join("\n");
                self.own_agent = is_own(&browser.agent);
                (self.links, self.browser) = (url, browser);
                self.unfold = true;
            }
            Err(e) => self.error = Some(sentence(&e)),
        }
    }

    fn has(&self, start: &str) -> bool {
        self.lines()
            .any(|l| l.to_ascii_lowercase().starts_with(start))
    }
}

fn is_own(agent: &str) -> bool {
    !agent.is_empty() && AGENTS.iter().all(|(_, a)| *a != agent)
}

pub(super) fn form(ui: &mut Ui, d: &mut Form, folders: &Folders, first: bool) -> Done {
    let mut asked = Done::No;
    let heading = match (&d.id, &d.torrent) {
        (Some(_), _) => "This download needs your help",
        (_, Some(_)) => "Download a torrent",
        _ => "Download to a remote",
    };
    title(ui, heading);
    scrolled(ui, 40.0, |ui| match d.id {
        Some(_) => {
            let text = "Open the page in your browser and start the download there. Then copy it as cURL and paste it here.";
            ui.label(format!("{} {text}", sentence(&d.why)));
            ui.add_space(8.0);
            links(ui, d, first, "Link");
            browser(ui, d);
        }
        None => asked = fields(ui, d, folders, first),
    });
    if let Some(e) = &d.error {
        error_text(ui, e);
    }
    let verb = if d.id.is_some() {
        "Try again"
    } else {
        "Download"
    };
    let done = buttons(ui, |ui| primary_button(ui, verb).clicked());
    match asked {
        Done::No => choose(done, Done::Download),
        asked => asked,
    }
}

fn head(ui: &mut Ui, text: &str) -> eframe::egui::Response {
    ui.label(RichText::new(text).font(semibold(14.0)))
}

fn hint(ui: &mut Ui, text: &str) {
    let t = Tokens::of(ui);
    ui.add(Label::new(RichText::new(text).font(regular(13.0)).color(t.muted)).wrap());
}

fn fields(ui: &mut Ui, d: &mut Form, folders: &Folders, first: bool) -> Done {
    let mut asked = Done::No;
    if let Some((_, name, files)) = &mut d.torrent {
        head(ui, name);
        parts(ui, files);
    } else {
        links(ui, d, first, "Links, one in each line");
        seen(ui, d);
        if ui.button("Open a torrent file…").clicked() {
            asked = Done::OpenTorrent;
        }
    }
    ui.add_space(8.0);
    let label = head(ui, "Save to");
    let to = place(ui, "to", &mut d.to, Want::Folder, folders).labelled_by(label.id);
    if to.changed() {
        d.error = None;
    }
    ui.add_space(4.0);
    let torrent = d.torrent.is_some() || d.has("magnet:");
    if d.torrent.is_none() && d.has("magnet:") {
        check(
            ui,
            &mut d.choose,
            "Let me choose the files of a magnet link",
        );
    }
    if torrent {
        let mut text = "Everyone who shares a torrent can see your internet address.".to_owned();
        if d.proxy {
            text += " Your proxy does not hide it.";
        }
        hint(ui, &text);
    }
    if d.torrent.is_none() {
        divide(ui);
        switch(ui, &mut d.direct, "Send straight to the remote");
        hint(
            ui,
            match d.direct {
                true => {
                    "Needs no space on this computer. It uses one connection and can't be paused."
                }
                false => {
                    "aria2 saves the file on this computer first, in several connections. Then it moves to the remote."
                }
            },
        );
        ui.add_space(6.0);
        browser(ui, d);
    }
    if let Some(can) = d.lacks
        && (!d.direct || torrent)
    {
        divide(ui);
        match can {
            true => {
                ui.horizontal(|ui| {
                    if ui.button("Install aria2").clicked() {
                        asked = Done::InstallAria2;
                    }
                    ui.label("Without it, this download waits.");
                });
            }
            false => hint(
                ui,
                "aria2 is not installed, so this download waits. The page Downloads tells how to get it.",
            ),
        }
    }
    asked
}

fn links(ui: &mut Ui, d: &mut Form, first: bool, name: &str) {
    let label = head(ui, name);
    let r = ui.add(
        TextEdit::multiline(&mut d.links)
            .hint_text("https://…  or  magnet:?…")
            .desired_width(f32::INFINITY)
            .desired_rows(if d.id.is_some() { 1 } else { 3 })
            .margin(FIELD),
    );
    if first {
        r.request_focus();
    }
    if r.changed() {
        d.changed = Instant::now();
        d.error = None;
        d.take_curl();
    }
    r.labelled_by(label.id);
    ui.add_space(4.0);
}

/// What the links lead to.
fn seen(ui: &mut Ui, d: &Form) {
    let t = Tokens::of(ui);
    let lines = d.lines().filter_map(|l| Some((l, d.found.get(l)?)));
    let all: Vec<_> = lines.collect();
    if all.is_empty() {
        return;
    }
    let row = |ui: &mut Ui, glyph: &str, tint, text: &str, end: &str| {
        let size = vec2(ui.available_width(), 20.0);
        ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
            ui.label(RichText::new(end).font(regular(13.0)).color(t.muted));
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.label(RichText::new(glyph).size(15.0).color(tint));
                ui.add(Label::new(RichText::new(text).font(regular(13.0))).truncate());
            });
        });
    };
    framed(ui, |ui| {
        ScrollArea::vertical()
            .id_salt("seen")
            .max_height(110.0)
            .show(ui, |ui| {
                for (_, seen) in all {
                    match seen {
                        Seen::Asking => {
                            row(ui, icon::CLOCK, t.muted, "Asking the server…", "");
                        }
                        Seen::Known(Ok((name, size))) => {
                            let size = size.map_or("size unknown".into(), format::size);
                            row(ui, icon::FILE, t.good, name, &size);
                        }
                        Seen::Known(Err(e)) => {
                            let text = match e {
                                LookError::Page | LookError::Refused(_) => {
                                    format!(
                                        "{}. A browser or a sign-in may help, see below.",
                                        sentence(&e.to_string()).trim_end_matches('.')
                                    )
                                }
                                e => sentence(&e.to_string()),
                            };
                            row(ui, icon::WARNING_CIRCLE, t.warn, &text, "");
                        }
                    }
                }
            });
    });
    ui.add_space(4.0);
}

fn framed(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    let t = Tokens::of(ui);
    Frame::new()
        .fill(t.bg)
        .corner_radius(RADIUS)
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.spacing_mut().interact_size.y = 18.0;
            add(ui);
        });
}

/// Everything that a server may want to know.
fn browser(ui: &mut Ui, d: &mut Form) {
    let open = std::mem::take(&mut d.unfold).then_some(true);
    let r = CollapsingHeader::new("This link needs a browser or a sign-in")
        .id_salt("browser")
        .open(open)
        .show(ui, |ui| {
            if d.id.is_none() {
                hint(ui, "Quickest: start the download in Chrome, Edge or Firefox. Open the developer tools (F12), then Network. Right-click the download, choose Copy as cURL, and paste it above as the link. That fills in everything here.");
                ui.add_space(6.0);
            }
            let mut changed = agent(ui, &mut d.browser.agent, &mut d.own_agent);
            let b = &mut d.browser;
            for (name, value, example, secret) in [
                ("Page with the link", &mut b.referer, "https://…", false),
                ("Cookies", &mut b.cookies, "session=…; user=…", true),
                ("User name", &mut b.user, "", false),
                ("Password", &mut b.password, "", true),
            ] {
                let label = head(ui, name);
                let r = ui.push_id(name, |ui| input(ui, value, example, secret));
                changed |= r.inner.labelled_by(label.id).changed();
                ui.add_space(2.0);
            }
            let label = head(ui, "Other headers, one in each line");
            let edit = TextEdit::multiline(&mut d.headers)
                .hint_text("X-Example: value")
                .desired_width(f32::INFINITY)
                .desired_rows(2)
                .margin(FIELD);
            changed |= ui.add(edit).labelled_by(label.id).changed();
            hint(ui, "Cookies, passwords and headers are never saved. After a restart, Remotarium asks for them again.");
            if changed {
                d.renew();
            }
        });
    // What opens would be below the edge otherwise.
    let open = r.fully_open();
    if open && !d.unfolded {
        r.header_response.scroll_to_me(Some(Align::Min));
    }
    d.unfolded = open;
}

/// Which browser a server sees. Returns whether it was changed.
fn agent(ui: &mut Ui, agent: &mut String, own: &mut bool) -> bool {
    head(ui, SEEN_AS);
    let changed = agents(ui, agent, own);
    ui.add_space(2.0);
    changed
}

const SEEN_AS: &str = "Browser that servers see";

pub fn agents(ui: &mut Ui, agent: &mut String, own: &mut bool) -> bool {
    let known = AGENTS.iter().find(|(_, a)| a == agent);
    let now = match known {
        _ if *own => "Another one",
        Some((name, _)) => name,
        None => "Remotarium",
    };
    let before = (agent.clone(), *own);
    let list = dropdown("agent", now).show_ui(ui, |ui| {
        for (name, value) in [("Remotarium", "")].into_iter().chain(AGENTS) {
            if ui.selectable_label(now == name, name).clicked() {
                (*agent, *own) = (value.into(), false);
            }
        }
        if ui.selectable_label(*own, "Another one").clicked() {
            *own = true;
        }
    });
    named(&list.response, SEEN_AS);
    if *own {
        input(ui, agent, "Mozilla/5.0 …", false).labelled_by(list.response.id);
    }
    (agent.clone(), *own) != before
}

/// Files of a torrent, to tick those that are wanted.
fn parts(ui: &mut Ui, files: &mut [Part]) {
    let t = Tokens::of(ui);
    let taken = files.iter().filter(|f| f.take);
    let (n, size) = taken.fold((0, 0), |(n, s), f| (n + 1, s + f.size));
    if files.len() > 1 {
        ui.horizontal(|ui| {
            let mut all = n == files.len();
            if check(ui, &mut all, "All files").changed() {
                files.iter_mut().for_each(|f| f.take = all);
            }
            let text = format!("{n} of {}, {}", files.len(), format::size(size));
            ui.label(RichText::new(text).color(t.muted));
        });
    }
    let most = (ui.ctx().content_rect().height() * 0.3).clamp(80.0, 260.0);
    let many = files.len();
    framed(ui, |ui| {
        ScrollArea::vertical()
            .id_salt("parts")
            .max_height(most)
            .auto_shrink([false, true])
            .show_rows(ui, 24.0, many, |ui, range| {
                for i in range {
                    let f = &mut files[i];
                    let size = vec2(ui.available_width(), 24.0);
                    ui.push_id(i, |ui| {
                        ui.allocate_ui_with_layout(
                            size,
                            Layout::right_to_left(Align::Center),
                            |ui| {
                                let size = RichText::new(format::size(f.size));
                                ui.label(size.font(regular(13.0)).color(t.muted));
                                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                    let name = RichText::new(&f.path).font(regular(13.0));
                                    match many {
                                        1 => drop(ui.add(Label::new(name).truncate())),
                                        _ => {
                                            ui.style_mut().wrap_mode =
                                                Some(eframe::egui::TextWrapMode::Truncate);
                                            check(ui, &mut f.take, name);
                                        }
                                    }
                                });
                            },
                        );
                    });
                }
            });
    });
}

/// Which files of a magnet link to take.
pub(super) fn choosing(ui: &mut Ui, name: &str, files: &mut [Part]) -> Done {
    title(ui, "Choose what to download");
    head(ui, name);
    parts(ui, files);
    let any = files.iter().any(|f| f.take);
    let done = buttons(ui, |ui| {
        ui.add_enabled_ui(any, |ui| primary_button(ui, "Download"))
            .inner
            .clicked()
    });
    choose(done, Done::TakeFiles)
}

/// Whether something would be lost without a question.
pub fn loses(d: &Download) -> bool {
    d.has_files() || d.direct && d.stage == Stage::Downloading
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form(links: &str) -> Form {
        Form {
            links: links.into(),
            to: "gdrive:Films".into(),
            ..Form::new(None, String::new())
        }
    }

    #[test]
    fn reads_every_line() {
        let mut f = form("https://a.com/1.zip\n\n  magnet:?xt=urn:btih:abc&dn=Set \n");
        f.direct = true;
        let all = f.finish().unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!((all[0].direct, all[1].direct), (true, false));
        assert_eq!(all[0].to, Location::remote("gdrive").join("Films"));
        f.links = "https://a.com/1.zip\nhello".into();
        assert!(f.finish().unwrap_err().starts_with("Line 2: "));
        f.links = "  \n".into();
        assert!(f.finish().is_err());
        f.to = "nowhere".into();
        assert!(f.finish().unwrap_err().starts_with("Save to"));
    }

    #[test]
    fn secrets_go_to_one_site_only() {
        let mut f = form("https://a.com/1\nhttps://a.com/2");
        f.browser.cookies = "sid=1".into();
        assert_eq!(f.finish().unwrap().len(), 2);
        f.links += "\nhttps://b.com/1";
        assert!(f.finish().unwrap_err().contains("one site"));
    }

    #[test]
    fn a_copied_request_fills_in_the_form() {
        let mut f =
            form("curl 'https://a.com/get?id=1' -H 'User-Agent: Odd/1' -b 'sid=1' -H 'X-Key: 5'");
        f.take_curl();
        assert_eq!(f.links, "https://a.com/get?id=1");
        assert!(f.own_agent && f.unfold);
        let new = f.finish().unwrap().remove(0);
        assert_eq!(new.browser.cookies, "sid=1");
        assert_eq!(new.browser.headers, [("X-Key".to_owned(), "5".to_owned())]);
    }
}
