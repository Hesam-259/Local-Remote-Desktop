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
    ("upload", "Upload", "بارگذاری"),
    ("tagline", "Private remote desktop for your local network", "میزکار راه دور خصوصی برای شبکه محلی شما"),
    ("nav_dashboard", "Dashboard", "داشبورد"),
    ("nav_devices", "Devices", "دستگاه‌ها"),
    ("nav_host", "Host", "میزبان"),
    ("nav_settings", "Settings", "تنظیمات"),
    ("nav_diagnostics", "Diagnostics", "عیب‌یابی"),
    ("this_device", "This device", "این دستگاه"),
    ("nearby_computers", "Nearby computers", "رایانه‌های نزدیک"),
    ("nearby_hint", "Computers found on your local network", "رایانه‌های پیداشده در شبکه محلی شما"),
    ("manual_connect", "Connect by address", "اتصال با نشانی"),
    ("manual_connect_hint", "Enter an IP address or host name, for example 192.168.1.20", "یک نشانی IP یا نام میزبان وارد کنید، برای نمونه ۱۹۲٫۱۶۸٫۱٫۲۰"),
    ("remote_access", "Remote access", "دسترسی راه دور"),
    ("remote_access_on", "Remote access is on", "دسترسی راه دور روشن است"),
    ("remote_access_off", "Remote access is off", "دسترسی راه دور خاموش است"),
    ("remote_access_desc", "Let other computers on this network connect to this screen.", "به رایانه‌های دیگر این شبکه اجازه دهید به این صفحه متصل شوند."),
    ("start_hosting", "Turn on", "روشن کردن"),
    ("stop_hosting", "Turn off", "خاموش کردن"),
    ("copy", "Copy", "رونوشت"),
    ("copied", "Copied", "رونوشت شد"),
    ("password_status", "Access password", "گذرواژه دسترسی"),
    ("password_set", "Set", "تعیین‌شده"),
    ("password_not_set", "Not set", "تعیین‌نشده"),
    ("recent_connections", "Recent connections", "اتصال‌های اخیر"),
    ("no_history", "No connections yet", "هنوز اتصالی برقرار نشده"),
    ("favorites", "Favorites", "برگزیده‌ها"),
    ("no_favorites", "Mark a device with a star to keep it here.", "با ستاره یک دستگاه را اینجا نگه دارید."),
    ("no_trusted", "No trusted devices yet. Pair with a device to trust it.", "هنوز دستگاه مورد اعتمادی نیست. برای اعتماد، دستگاه را جفت کنید."),
    ("no_blocked", "No blocked devices.", "هیچ دستگاه مسدودی نیست."),
    ("discover_now", "Search again", "جستجوی دوباره"),
    ("connect", "Connect", "اتصال"),
    ("pair", "Pair", "جفت‌سازی"),
    ("revoke", "Revoke trust", "لغو اعتماد"),
    ("block", "Block", "مسدود کردن"),
    ("unblock", "Unblock", "رفع مسدودی"),
    ("rename", "Rename", "تغییر نام"),
    ("save", "Save", "ذخیره"),
    ("cancel", "Cancel", "انصراف"),
    ("restore", "Restore", "بازگردانی"),
    ("back", "Back", "بازگشت"),
    ("retry", "Try again", "تلاش دوباره"),
    ("requested_permissions", "Requested permissions", "دسترسی‌های درخواستی"),
    ("incoming_hint", "Approve only if you expect this computer to connect.", "تنها وقتی تأیید کنید که انتظار اتصال این رایانه را دارید."),
    ("pairing_code_hint", "Compare the code shown here with the code on the controlling computer before you approve.", "پیش از تأیید، کد نمایش‌داده‌شده را با کد رایانه کنترل‌کننده مقایسه کنید."),
    ("auth_mode", "Sign-in method", "روش ورود"),
    ("auth_approval", "Ask the remote user", "پرسش از کاربر راه دور"),
    ("auth_password", "With access password", "با گذرواژه دسترسی"),
    ("auth_pair", "Pair with code", "جفت‌سازی با کد"),
    ("pairing_code_field", "6-digit pairing code", "کد جفت‌سازی ۶ رقمی"),
    ("permissions", "Permissions", "دسترسی‌ها"),
    ("connect_to", "Connect to", "اتصال به"),
    ("address_placeholder", "192.168.1.20 or host name", "۱۹۲٫۱۶۸٫۱٫۲۰ یا نام میزبان"),
    ("connecting_to", "Connecting…", "در حال اتصال…"),
    ("connection_failed", "Connection failed", "اتصال ناموفق بود"),
    ("connected_to", "Connected to", "متصل به"),
    ("viewer_fit", "Fit to window", "تناسب با پنجره"),
    ("viewer_original", "Original size", "اندازه اصلی"),
    ("fullscreen", "Full screen", "تمام‌صفحه"),
    ("exit_fullscreen", "Exit full screen", "خروج از تمام‌صفحه"),
    ("disconnect", "Disconnect", "قطع اتصال"),
    ("reconnect", "Reconnect", "اتصال مجدد"),
    ("monitor", "Monitor", "نمایشگر"),
    ("image_quality", "Image quality", "کیفیت تصویر"),
    ("frame_rate", "Frame rate", "نرخ فریم"),
    ("bitrate_limit", "Bitrate limit (kbit/s)", "محدودیت نرخ بیت (کیلوبیت بر ثانیه)"),
    ("clipboard_sync", "Clipboard sync", "همگام‌سازی کلیپ‌بورد"),
    ("files", "Files", "فایل‌ها"),
    ("session_info", "Session", "نشست"),
    ("send", "Send", "فرستادن"),
    ("message_placeholder", "Write a message…", "پیامی بنویسید…"),
    ("no_messages", "No messages yet", "هنوز پیامی نیست"),
    ("upload_file", "Send a file to the remote computer", "فرستادن فایل به رایانه راه دور"),
    ("local_file_path", "Local file path", "مسیر فایل محلی"),
    ("send_file", "Send file", "فرستادن فایل"),
    ("remote_files", "Files on the remote computer", "فایل‌های رایانه راه دور"),
    ("refresh_files", "Refresh list", "تازه‌سازی فهرست"),
    ("download", "Download", "دریافت"),
    ("download_to", "Save downloads in", "ذخیره دریافت‌شده‌ها در"),
    ("share_folder_hint", "The remote computer offers files from its shared folder.", "رایانه راه دور فایل‌های پوشه اشتراکی خود را عرضه می‌کند."),
    ("no_remote_files", "The remote share folder is empty or not available.", "پوشه اشتراکی راه دور خالی یا در دسترس نیست."),
    ("start_recording", "Record session", "ضبط نشست"),
    ("stop_recording", "Stop recording", "پایان ضبط"),
    ("session_id", "Session ID", "شناسه نشست"),
    ("codec", "Codec", "کدگذاری"),
    ("permissions_granted", "Granted permissions", "دسترسی‌های داده‌شده"),
    ("you", "You", "شما"),
    ("fullscreen_hint", "Press Esc to exit full screen", "برای خروج از تمام‌صفحه کلید Esc را فشار دهید"),
    ("keyboard_hint", "Click the picture to send keyboard input", "برای فرستادن ورودی صفحه‌کلید روی تصویر کلیک کنید"),
    ("video_only", "The remote screen is shown here", "تصویر صفحه راه دور اینجا نمایش داده می‌شود"),
    ("quality_title", "Streaming quality", "کیفیت پخش"),
    ("host_running_desc", "Waiting for connections on the local network", "در انتظار اتصال‌ها در شبکه محلی"),
    ("host_stopped_desc", "No one can connect to this computer", "هیچ‌کس نمی‌تواند به این رایانه متصل شود"),
    ("active_sessions", "Active sessions", "نشست‌های فعال"),
    ("no_active_sessions", "No active remote sessions", "هیچ نشست راه دوری فعال نیست"),
    ("security_events", "Security events", "رویدادهای امنیتی"),
    ("no_events", "No security events yet", "هنوز رویداد امنیتی ثبت نشده"),
    ("permissions_policy", "Who gets which permissions", "هر دستگاه چه دسترسی‌هایی دارد"),
    ("trusted_permissions", "Permissions for trusted devices", "دسترسی‌های دستگاه‌های مورد اعتماد"),
    ("default_permissions", "Permissions for approved devices", "دسترسی‌های دستگاه‌های تأییدشده"),
    ("unattended_desc", "Trusted devices with the access password can connect without a prompt.", "دستگاه‌های مورد اعتماد با گذرواژه دسترسی می‌توانند بدون پرسش متصل شوند."),
    ("require_trusted", "Unattended access needs a trusted device", "دسترسی بدون حضور نیازمند دستگاه مورد اعتماد است"),
    ("allow_pairing", "Allow pairing with a code", "اجازه جفت‌سازی با کد"),
    ("identity_pairing_desc", "Share your device ID with a partner so they can find you. Pair once to establish trust; later connections from paired devices do not need a new prompt.", "شناسه دستگاه خود را با همکار به اشتراک بگذارید تا شما را پیدا کند. یک بار جفت کنید تا اعتماد برقرار شود؛ اتصال‌های بعدی از دستگاه‌های جفت‌شده پرسش تازه نمی‌خواهند."),
    ("display_server", "Display server", "کارساز نمایش"),
    ("capture_backend", "Screen capture", "ضبط صفحه"),
    ("config_file", "Configuration file", "پرونده پیکربندی"),
    ("english", "English", "انگلیسی"),
    ("persian", "فارسی", "فارسی"),
    ("port", "Port", "درگاه"),
    ("port_desc", "UDP port for remote sessions (default 47821).", "درگاه UDP برای نشست‌های راه دور (پیش‌فرض ۴۷۸۲۱)."),
    ("password_section_desc", "Allow controllers to sign in with a password. Stored only as an Argon2id hash.", "به کنترل‌کننده‌ها اجازه ورود با گذرواژه را بدهید. فقط به صورت درهم‌ساز Argon2id ذخیره می‌شود."),
    ("new_password", "New password", "گذرواژه نو"),
    ("confirm_password", "Repeat password", "تکرار گذرواژه"),
    ("set_password", "Set password", "تعیین گذرواژه"),
    ("clear_password", "Remove password", "حذف گذرواژه"),
    ("password_mismatch", "The passwords do not match", "گذرواژه‌ها یکسان نیستند"),
    ("password_too_short", "Use at least 8 characters", "دست‌کم ۸ نویسه به کار ببرید"),
    ("password_updated", "Access password saved", "گذرواژه دسترسی ذخیره شد"),
    ("password_cleared", "Access password removed", "گذرواژه دسترسی حذف شد"),
    ("clipboard_desc", "Share copied text in both directions.", "متن رونوشت‌شده را در هر دو جهت به اشتراک بگذارید."),
    ("file_transfer_desc", "Allow file upload to this computer and download from its share folder.", "اجازه بارگذاری فایل به این رایانه و دریافت از پوشه اشتراکی آن را بدهید."),
    ("share_folder", "Shared folder", "پوشه اشتراکی"),
    ("receive_folder", "Received files", "فایل‌های دریافتی"),
    ("recording_folder", "Recordings folder", "پوشه ضبط‌ها"),
    ("recording_desc", "Save sessions as MJPEG video files.", "نشست‌ها را به صورت پرونده ویدیویی MJPEG ذخیره کنید."),
    ("streaming", "Video and performance", "ویدیو و کارایی"),
    ("max_fps", "Maximum frame rate", "بیشترین نرخ فریم"),
    ("jpeg_quality", "JPEG quality", "کیفیت JPEG"),
    ("max_bitrate", "Maximum bitrate (kbit/s)", "بیشترین نرخ بیت (کیلوبیت بر ثانیه)"),
    ("startup_desc", "Start the desktop application when you sign in.", "برنامه رومیزی را هنگام ورود به سیستم راه‌اندازی کن."),
    ("startup_failed", "Could not change the start-up setting", "تنظیم راه‌اندازی خودکار تغییر نکرد"),
    ("audio_unavailable", "Audio streaming is not available in this version.", "پخش صدا در این نسخه در دسترس نیست."),
    ("video_unavailable", "This version streams MJPEG video. H.264 and hardware encoding are not available.", "این نسخه ویدیوی MJPEG پخش می‌کند. H.264 و کدگذاری سخت‌افزاری در دسترس نیستند."),
    ("save_settings", "Save changes", "ذخیره تغییرات"),
    ("settings_saved", "Settings saved", "تنظیمات ذخیره شد"),
    ("settings_desc", "Changes are saved to your local configuration file only.", "تغییرات فقط در پرونده پیکربندی محلی شما ذخیره می‌شوند."),
    ("run_diagnostics", "Run checks", "اجرای بررسی‌ها"),
    ("diag_version", "Application version", "نسخه برنامه"),
    ("diag_os", "Operating system", "سیستم‌عامل"),
    ("diag_display", "Display server", "کارساز نمایش"),
    ("diag_codecs", "Supported codecs", "کدگذاری‌های پشتیبانی‌شده"),
    ("diag_port_check", "Session port", "درگاه نشست"),
    ("diag_port_free", "free", "آزاد"),
    ("diag_port_busy", "in use or unavailable", "در حال استفاده یا در دسترس نیست"),
    ("diag_codec_ok", "JPEG encode and decode work", "رمزگذاری و رمزگشایی JPEG کار می‌کند"),
    ("diag_codec_fail", "JPEG self-test failed", "خودآزمایی JPEG شکست خورد"),
    ("diag_capture", "Screen capture", "ضبط صفحه"),
    ("diag_capture_ok", "Capture works", "ضبط صفحه کار می‌کند"),
    ("diag_capture_fail", "Capture failed", "ضبط صفحه شکست خورد"),
    ("diag_clipboard", "Clipboard", "کلیپ‌بورد"),
    ("diag_clipboard_ok", "Clipboard works", "کلیپ‌بورد کار می‌کند"),
    ("diag_clipboard_unavailable", "Clipboard is not available", "کلیپ‌بورد در دسترس نیست"),
    ("diag_network", "Discovery", "شناسایی"),
    ("diag_firewall", "Firewall", "دیوار آتش"),
    ("diag_firewall_hint", "Allow UDP 47820 and the session port on private networks.", "UDP 47820 و درگاه نشست را در شبکه‌های خصوصی مجاز کنید."),
    ("clear_history", "Clear history", "پاک کردن تاریخچه"),
    ("history_cleared", "History cleared", "تاریخچه پاک شد"),
    ("tray_open", "Open Local Remote Desktop", "باز کردن میزکار راه دور محلی"),
    ("tray_toggle_host", "Turn remote access on or off", "روشن یا خاموش کردن دسترسی راه دور"),
    ("tray_settings", "Settings", "تنظیمات"),
    ("tray_quit", "Quit", "خروج"),
    ("tray_tooltip_on", "Remote access is on", "دسترسی راه دور روشن است"),
    ("tray_tooltip_off", "Remote access is off", "دسترسی راه دور خاموش است"),
    ("incoming_session_notice", "Incoming connection from", "اتصال ورودی از"),
    ("chat_from", "Message from", "پیام از"),
    ("downloaded_notice", "File downloaded", "فایل دریافت شد"),
    ("pairing_added", "Device paired and trusted", "دستگاه جفت و مورد اعتماد شد"),
    ("paired_badge", "Trusted", "مورد اعتماد"),
    ("unattended_badge", "Unattended", "بدون حضور"),
    ("perm_view", "View screen", "دیدن صفحه"),
    ("perm_mouse", "Control mouse", "کنترل ماوس"),
    ("perm_keyboard", "Control keyboard", "کنترل صفحه‌کلید"),
    ("perm_clipboard", "Use clipboard", "استفاده از کلیپ‌بورد"),
    ("perm_file_transfer", "Transfer files", "انتقال فایل"),
    ("perm_audio", "Audio", "صدا"),
    ("perm_recording", "Recording", "ضبط"),
    ("perm_display", "Change display", "تغییر نمایشگر"),
    ("perm_system", "Lock computer", "قفل کردن رایانه"),
    ("about", "About", "درباره"),
    ("about_desc", "LAN-only remote desktop. No account, no cloud, no telemetry. All traffic stays on your local network.", "میزکار راه دور فقط در شبکه محلی. بدون حساب، بدون ابر، بدون ردیابی. همه ترافیک در شبکه محلی شما می‌ماند."),
    ("no_password_warning", "No access password is set. Only approve connection requests you expect.", "گذرواژه دسترسی تعیین نشده است. تنها درخواست‌های اتصالی را تأیید کنید که انتظارشان را دارید."),
    ("search_placeholder", "Search devices", "جستجوی دستگاه‌ها"),
    ("apply", "Apply", "اعمال"),
    ("dialog_connect_title", "Connect to a computer", "اتصال به یک رایانه"),
    ("dialog_approval_title", "Incoming connection request", "درخواست اتصال ورودی"),
    ("dialog_pair_title", "Pair with a computer", "جفت‌سازی با یک رایانه"),
    ("host_password_warning", "Password sign-in is disabled until you set an access password.", "تا زمانی که گذرواژه دسترسی تعیین نکنید، ورود با گذرواژه غیرفعال است."),
    ("viewer_no_frame", "Waiting for the first frame…", "در انتظار نخستین تصویر…"),
    ("recording_started", "Recording started", "ضبط آغاز شد"),
    ("recording_stopped", "Recording stopped", "ضبط پایان یافت"),
    ("saved_at", "Saved to", "ذخیره‌شده در"),
    ("error_prefix", "Error", "خطا"),
    ("duration_now", "just now", "همین حالا"),
    ("forget", "Forget", "فراموش کردن"),
    ("device_permissions", "Permissions", "دسترسی‌ها"),
    ("deleting_trusted", "Trust revoked", "اعتماد لغو شد"),
    ("blocked_notice", "Device blocked", "دستگاه مسدود شد"),
    ("unblocked_notice", "Device unblocked", "مسدودی دستگاه برداشته شد"),
    ("favorite_added", "Added to favorites", "به برگزیده‌ها افزوده شد"),
    ("favorite_removed", "Removed from favorites", "از برگزیده‌ها حذف شد"),
    ("renamed_notice", "Device renamed", "نام دستگاه تغییر کرد"),
    ("host_turned_on", "Remote access turned on", "دسترسی راه دور روشن شد"),
    ("host_turned_off", "Remote access turned off", "دسترسی راه دور خاموش شد"),
    ("host_error", "Remote access could not start", "دسترسی راه دور آغاز نشد"),
    ("err_blocked", "This device is blocked by the remote computer.", "این دستگاه توسط رایانه راه دور مسدود شده است."),
    ("err_pairing_disabled", "Pairing is disabled on the remote computer.", "جفت‌سازی در رایانه راه دور غیرفعال است."),
    ("err_wrong_pairing_code", "The pairing code does not match.", "کد جفت‌سازی یکسان نیست."),
    ("err_rejected", "The remote user rejected the connection.", "کاربر راه دور اتصال را رد کرد."),
    ("err_password_not_configured", "No access password is set on the remote computer.", "در رایانه راه دور گذرواژه دسترسی تعیین نشده است."),
    ("err_pairing_code_required", "A pairing code is required.", "کد جفت‌سازی لازم است."),
    ("err_identity", "The remote device identity does not match the expected device.", "شناسه دستگاه راه دور با دستگاه مورد انتظار یکسان نیست."),
    ("err_invalid_address", "Enter a valid IP address or host name.", "یک نشانی IP یا نام میزبان معتبر وارد کنید."),
    ("err_unsupported", "The remote computer cannot start a remote session.", "رایانه راه دور نمی‌تواند نشست راه دور را آغاز کند."),
    ("err_connection", "Connection failed. Check the address and the network.", "اتصال ناموفق بود. نشانی و شبکه را بررسی کنید."),
    ("clipboard_received", "Remote clipboard copied to this computer.", "کلیپ‌بورد راه دور در این رایانه رونوشت شد."),
    ("clipboard_sent", "Local clipboard sent to the remote computer.", "کلیپ‌بورد محلی به رایانه راه دور فرستاده شد."),
    ("clipboard_empty", "The clipboard is empty.", "کلیپ‌بورد خالی است."),
    ("recording_disabled", "Recording is turned off in Settings.", "ضبط در تنظیمات خاموش است."),
    ("recording_failed", "Recording could not start.", "ضبط آغاز نشد."),
    ("file_path_missing", "Enter the path of a local file first.", "نخست مسیر یک فایل محلی را وارد کنید."),
    ("pairing_code_ready", "Compare this code with the host screen, then press Pair again.", "این کد را با صفحه میزبان مقایسه کنید، سپس دوباره جفت‌سازی را بزنید."),
    ("session_ended_remote", "The remote computer ended the session.", "رایانه راه دور نشست را پایان داد."),
    ("startup_unsupported", "Start-up could not be changed on this system.", "راه‌اندازی خودکار در این سیستم تغییر نکرد."),
    ("err_password_required", "Enter the access password.", "گذرواژه دسترسی را وارد کنید."),
    ("err_invalid_port", "Enter a port number between 1 and 65535.", "شماره درگاهی بین ۱ و ۶۵۵۳۵ وارد کنید."),
    ("err_invalid_value", "Enter a valid number.", "یک عدد معتبر وارد کنید."),
    ("err_codec", "The remote computer has no common video codec.", "رایانه راه دور کدگذاری ویدیویی مشترکی ندارد."),
    ("err_permission_denied", "The remote computer did not grant that permission.", "رایانه راه دور آن دسترسی را نداد."),
    ("err_no_such_monitor", "The selected monitor is not available.", "نمایشگر انتخاب‌شده در دسترس نیست."),
    ("err_lock_failed", "The remote computer could not be locked.", "قفل کردن رایانه راه دور ممکن نشد."),
    ("err_clipboard_unavailable", "The clipboard is not available on the remote computer.", "کلیپ‌بورد در رایانه راه دور در دسترس نیست."),
    ("err_file_transfer", "The file could not be transferred.", "انتقال فایل ممکن نشد."),
    ("discovered_toast", "Searching for devices on the local network…", "در حال جستجوی دستگاه‌ها در شبکه محلی…"),
    ("privacy_mode", "Privacy mode", "حالت حریم خصوصی"),
    ("privacy_mode_desc", "Remote sessions receive a black frame instead of your screen. The physical monitor is NOT turned off and the local user always sees active sessions.", "نشست‌های راه دور به جای صفحه شما تصویر سیاه دریافت می‌کنند. نمایشگر فیزیکی خاموش نمی‌شود و کاربر محلی همیشه نشست‌های فعال را می‌بیند."),
    ("privacy_banner", "Privacy mode is on: remote viewers receive a black screen. Your physical monitor is not affected.", "حالت حریم خصوصی روشن است: بینندگان راه دور صفحه سیاه می‌بینند. نمایشگر فیزیکی شما تغییری نمی‌کند."),
    ("cancel_transfer", "Cancel transfer", "لغو انتقال"),
    ("release_keys", "Release keys", "آزادسازی کلیدها"),
    ("keys_released", "All remote keys and buttons released", "همه کلیدها و دکمه‌های راه دور آزاد شدند"),
    ("transfer_busy", "Another file transfer is already in progress", "انتقال فایل دیگری در حال انجام است"),
    ("transfer_cancelled", "Transfer cancelled", "انتقال لغو شد"),
    ("recording_error", "Recording stopped because writing failed", "ضبط به دلیل خطای نوشتن متوقف شد"),
    ("apply_resolution", "Change remote resolution", "تغییر تفکیک‌پذیری راه دور"),
    ("width_label", "Width", "عرض"),
    ("height_label", "Height", "ارتفاع"),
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
