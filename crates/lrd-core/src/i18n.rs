//! Localization (English and Persian). Persian is right-to-left; the
//! `dir` helper exposes the text direction for UI layers.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    En,
    Fa,
}

impl Lang {
    pub fn parse(s: &str) -> Lang {
        match s.to_lowercase().as_str() {
            "fa" | "fa-ir" | "persian" | "farsi" => Lang::Fa,
            _ => Lang::En,
        }
    }
    pub fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::Fa => "fa",
        }
    }
    /// Text direction for the language.
    pub fn dir(self) -> &'static str {
        match self {
            Lang::En => "ltr",
            Lang::Fa => "rtl",
        }
    }
    pub fn is_rtl(self) -> bool {
        matches!(self, Lang::Fa)
    }
}

/// Translation keys used by the agent and the CLI.
pub const KEYS: &[(&str, &str, &str)] = &[
    ("app_name", "Local Remote Desktop", "میزکار راه دور محلی"),
    (
        "discovering",
        "Discovering devices on the local network...",
        "در حال جستجوی دستگاه‌ها در شبکه محلی...",
    ),
    (
        "no_devices",
        "No devices found. Use manual connection by IP address.",
        "دستگاهی پیدا نشد. از اتصال دستی با نشانی IP استفاده کنید.",
    ),
    ("devices_found", "Devices found", "دستگاه‌های پیداشده"),
    ("local_device", "This device", "این دستگاه"),
    ("device_name", "Device name", "نام دستگاه"),
    ("device_id", "Device ID", "شناسه دستگاه"),
    ("status", "Status", "وضعیت"),
    ("address", "Address", "نشانی"),
    ("online", "Online", "برخط"),
    ("offline", "Offline", "غیربرخط"),
    ("connecting", "Connecting", "در حال اتصال"),
    ("authenticating", "Authenticating", "در حال احراز هویت"),
    (
        "waiting_approval",
        "Waiting for approval",
        "در انتظار تأیید",
    ),
    ("connected", "Connected", "متصل"),
    ("reconnecting", "Reconnecting", "در حال اتصال مجدد"),
    ("disconnected", "Disconnected", "قطع شد"),
    ("error", "Error", "خطا"),
    (
        "incoming_request",
        "Incoming connection request",
        "درخواست اتصال ورودی",
    ),
    ("from", "from", "از"),
    (
        "requests_permissions",
        "Requested permissions",
        "دسترسی‌های درخواستی",
    ),
    ("approve", "Approve", "تأیید"),
    ("reject", "Reject", "رد"),
    ("pairing_code", "Pairing code", "کد جفت‌سازی"),
    ("password", "Password", "گذرواژه"),
    ("wrong_password", "Invalid password", "گذرواژه نامعتبر"),
    (
        "too_many_attempts",
        "Too many attempts. Try again later.",
        "تلاش‌های بیش از حد. بعداً دوباره امتحان کنید.",
    ),
    (
        "trusted_devices",
        "Trusted devices",
        "دستگاه‌های مورد اعتماد",
    ),
    ("blocked_devices", "Blocked devices", "دستگاه‌های مسدود"),
    (
        "pair_success",
        "Device paired successfully",
        "دستگاه با موفقیت جفت شد",
    ),
    ("pair_failed", "Pairing failed", "جفت‌سازی ناموفق بود"),
    (
        "session_started",
        "Remote session started",
        "نشست راه دور آغاز شد",
    ),
    (
        "session_ended",
        "Remote session ended",
        "نشست راه دور پایان یافت",
    ),
    (
        "session_active",
        "Remote session active",
        "نشست راه دور فعال است",
    ),
    ("end_session", "End session", "پایان نشست"),
    (
        "unattended_on",
        "Unattended access is enabled",
        "دسترسی بدون حضور فعال است",
    ),
    (
        "unattended_off",
        "Unattended access is disabled",
        "دسترسی بدون حضور غیرفعال است",
    ),
    ("settings", "Settings", "تنظیمات"),
    ("general", "General", "عمومی"),
    ("language", "Language", "زبان"),
    ("appearance", "Appearance", "ظاهر"),
    ("devices", "Devices", "دستگاه‌ها"),
    ("network", "Network", "شبکه"),
    ("security", "Security", "امنیت"),
    ("unattended", "Unattended access", "دسترسی بدون حضور"),
    ("display", "Display", "نمایش"),
    ("performance", "Performance", "کارایی"),
    ("audio", "Audio", "صدا"),
    ("input", "Input", "ورودی"),
    ("clipboard", "Clipboard", "کلیپ‌بورد"),
    ("file_transfer", "File transfer", "انتقال فایل"),
    ("startup", "Startup", "راه‌اندازی"),
    ("diagnostics", "Diagnostics", "عیب‌یابی"),
    ("logs", "Logs", "گزارش‌ها"),
    ("history", "Connection history", "تاریخچه اتصال"),
    ("dark", "Dark", "تیره"),
    ("light", "Light", "روشن"),
    ("system_theme", "System theme", "تم سیستم"),
    ("view_only", "View only", "فقط مشاهده"),
    (
        "permission_denied",
        "Permission denied by the remote device",
        "دسترسی توسط دستگاه راه دور رد شد",
    ),
    ("file_sent", "File sent", "فایل ارسال شد"),
    ("file_received", "File received", "فایل دریافت شد"),
    (
        "file_failed",
        "File transfer failed",
        "انتقال فایل ناموفق بود",
    ),
    ("recording", "Recording", "ضبط"),
    ("chat", "Chat", "گفتگو"),
    (
        "lock_remote",
        "Lock remote workstation",
        "قفل کردن ایستگاه راه دور",
    ),
    (
        "wayland_unsupported",
        "Wayland capture is not supported in this version. Log into an X11 session.",
        "ضبط تصویر در Wayland در این نسخه پشتیبانی نمی‌شود. وارد نشست X11 شوید.",
    ),
    (
        "synthetic_warning",
        "Synthetic test backend is active (not a real screen).",
        "پس‌زمینه آزمایشی مصنوعی فعال است (صفحه واقعی نیست).",
    ),
    ("version", "Version", "نسخه"),
    ("quit", "Quit", "خروج"),
    ("monitors", "Monitors", "نمایشگرها"),
    ("metrics", "Metrics", "سنجه‌ها"),
    ("fps", "FPS", "فریم بر ثانیه"),
    ("ping", "Ping", "پینگ"),
    ("bitrate", "Bitrate", "نرخ بیت"),
    ("resolution", "Resolution", "تفکیک‌پذیری"),
    ("dropped_frames", "Dropped frames", "فریم‌های افتاده"),
];

pub fn tr(lang: Lang, key: &str) -> &'static str {
    for (k, en, fa) in KEYS {
        if *k == key {
            return match lang {
                Lang::En => en,
                Lang::Fa => fa,
            };
        }
    }
    // Unknown keys return the key itself so missing translations are visible.
    Box::leak(key.to_string().into_boxed_str())
}

/// Format a number with Persian digits when the language is Persian.
pub fn format_number(lang: Lang, n: u64) -> String {
    let s = n.to_string();
    match lang {
        Lang::En => s,
        Lang::Fa => s
            .chars()
            .map(|c| match c {
                '0'..='9' => char::from_u32('۰' as u32 + (c as u32 - '0' as u32)).unwrap_or(c),
                _ => c,
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_has_both_translations() {
        let mut seen = std::collections::HashSet::new();
        for (k, en, fa) in KEYS {
            assert!(seen.insert(*k), "duplicate key {k}");
            assert!(!en.trim().is_empty(), "empty English for {k}");
            assert!(!fa.trim().is_empty(), "empty Persian for {k}");
            // Persian strings must contain Persian characters.
            assert!(
                fa.chars().any(|c| ('\u{0600}'..='\u{06FF}').contains(&c)),
                "Persian translation for {k} has no Persian letters"
            );
        }
    }

    #[test]
    fn lang_parse_direction_and_digits() {
        assert_eq!(Lang::parse("fa"), Lang::Fa);
        assert_eq!(Lang::parse("FA-IR"), Lang::Fa);
        assert_eq!(Lang::parse("en"), Lang::En);
        assert_eq!(Lang::parse("de"), Lang::En);
        assert!(Lang::Fa.is_rtl());
        assert_eq!(Lang::Fa.dir(), "rtl");
        assert_eq!(Lang::En.dir(), "ltr");
        assert_eq!(format_number(Lang::En, 120), "120");
        assert_eq!(format_number(Lang::Fa, 120), "۱۲۰");
        assert_eq!(tr(Lang::Fa, "connected"), "متصل");
    }
}
