//! Fake data for the design mockups. Removed when the real core is connected.

pub struct Row {
    pub name: &'static str,
    pub folder: bool,
    pub size: &'static str,
    pub date: &'static str,
    pub selected: bool,
}

const fn row(
    name: &'static str,
    folder: bool,
    size: &'static str,
    date: &'static str,
    selected: bool,
) -> Row {
    Row {
        name,
        folder,
        size,
        date,
        selected,
    }
}

pub const LEFT: &[Row] = &[
    row("Family", true, "", "18 Dec 2026", false),
    row("Goa trip", true, "", "12 Dec 2026", true),
    row("Scans", true, "", "02 Nov 2026", false),
    row("birthday-cake.jpg", false, "4.1 MB", "12 Dec 2026", false),
    row("drone-sunset.mp4", false, "1.2 GB", "12 Dec 2026", true),
    row(
        "invoice é & notes #4.pdf",
        false,
        "318 KB",
        "09 Dec 2026",
        false,
    ),
    row("परिवार की तस्वीर.png", false, "2.7 MB", "03 Dec 2026", false),
    row(
        "raw-export-2026-11-28.zip",
        false,
        "8.4 GB",
        "28 Nov 2026",
        false,
    ),
    row("readme.txt", false, "2 KB", "14 Nov 2026", false),
];

pub const RIGHT: &[Row] = &[
    row("2024", true, "", "31 Dec 2024", false),
    row("2025", true, "", "31 Dec 2025", false),
    row("Goa trip", true, "", "12 Dec 2026", false),
    row("catalog.db", false, "46 MB", "20 Dec 2026", false),
    row("restore-notes.txt", false, "6 KB", "01 Dec 2026", false),
];

pub const PROVIDERS: &[(&str, &str)] = &[
    ("Google Drive", "drive"),
    ("Microsoft OneDrive", "onedrive"),
    ("Dropbox", "dropbox"),
    ("Amazon S3 and compatible", "s3"),
    ("SFTP", "sftp"),
    ("WebDAV", "webdav"),
    ("Backblaze B2", "b2"),
    ("Encrypt another remote", "crypt"),
    ("Mega", "mega"),
    ("pCloud", "pcloud"),
    ("SMB / Windows share", "smb"),
];
