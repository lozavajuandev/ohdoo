use url::Url;

use crate::Instance;

/// Where the navigation happens. Some engines do not say; see the caller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Frame {
    Main,
    Embedded,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Allow,
    OpenExternally,
    Block,
}

/// A tab only ever shows its own instance or its sign-in provider. Embedded
/// frames may load the web (maps, videos, payments), never local content.
pub fn decide(instance: &Instance, url: &Url, frame: Frame) -> Decision {
    if is_inside(instance, url) {
        return Decision::Allow;
    }
    match (url.scheme(), frame) {
        ("https", _) if is_sign_in(instance, url) => Decision::Allow,
        ("https" | "http" | "data" | "blob", Frame::Embedded) => Decision::Allow,
        _ if is_openable_externally(url) => Decision::OpenExternally,
        _ => Decision::Block,
    }
}

/// Whether an address is of the instance itself, or an empty page for it to fill.
/// A watcher goes nowhere else: nobody is there to sign in or to look at another
/// site. That holds for its frames too where the engine asks about them, which the
/// one of Windows does not.
pub fn is_inside(instance: &Instance, url: &Url) -> bool {
    instance.owns(url) || matches!(url.as_str(), "about:blank" | "about:srcdoc")
}

/// Schemes we hand to the system. Anything else could start another program
/// with arguments chosen by the page.
pub fn is_openable_externally(url: &Url) -> bool {
    matches!(url.scheme(), "https" | "http" | "mailto" | "tel")
}

fn is_sign_in(instance: &Instance, url: &Url) -> bool {
    url.host_str()
        .is_some_and(|host| instance.sign_in_hosts.contains(host))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse_address;

    fn check(url: &str, frame: Frame) -> Decision {
        let instance = Instance::new("", parse_address("erp.example.com").unwrap());
        decide(&instance, &Url::parse(url).unwrap(), frame)
    }

    #[test]
    fn main_frame_stays_in_its_instance() {
        use Decision::*;
        let cases = [
            ("https://erp.example.com/odoo/contacts", Allow),
            ("blob:https://erp.example.com/0b1c", Allow),
            ("about:blank", Allow),
            ("https://accounts.odoo.com/oauth2/auth", Allow),
            ("http://accounts.odoo.com/oauth2/auth", OpenExternally),
            ("http://erp.example.com/", OpenExternally),
            ("https://erp.example.com:8443/", OpenExternally),
            ("https://erp.example.com.evil.test/", OpenExternally),
            ("https://erp.example.com@evil.test/", OpenExternally),
            ("mailto:a@example.com", OpenExternally),
            ("blob:https://evil.test/0b1c", Block),
            ("data:text/html,hi", Block),
            ("file:///etc/passwd", Block),
            ("javascript:alert(1)", Block),
            ("smb://host/share", Block),
            ("tauri://localhost/index.html", Block),
        ];
        for (url, expected) in cases {
            assert_eq!(check(url, Frame::Main), expected, "{url}");
        }
    }

    #[test]
    fn a_watcher_stays_in_its_instance() {
        let instance = Instance::new("", parse_address("erp.example.com").unwrap());
        let cases = [
            ("https://erp.example.com/odoo/discuss", true),
            ("blob:https://erp.example.com/0b1c", true),
            ("about:blank", true),
            ("about:srcdoc", true),
            // Nobody is there to sign in, nor to look at a map.
            ("https://accounts.odoo.com/oauth2/auth", false),
            ("https://www.youtube.com/embed/x", false),
            ("http://erp.example.com/", false),
            ("https://erp.example.com.evil.test/", false),
            ("data:text/html,hi", false),
            ("mailto:a@example.com", false),
            ("file:///etc/passwd", false),
            ("tauri://localhost/index.html", false),
        ];
        for (url, expected) in cases {
            let inside = is_inside(&instance, &Url::parse(url).unwrap());
            assert_eq!(inside, expected, "{url}");
        }
    }

    #[test]
    fn embedded_frames_may_show_the_web_only() {
        use Decision::*;
        let cases = [
            ("https://www.youtube.com/embed/x", Allow),
            ("data:text/html,hi", Allow),
            ("about:srcdoc", Allow),
            ("file:///etc/passwd", Block),
            ("tauri://localhost/index.html", Block),
        ];
        for (url, expected) in cases {
            assert_eq!(check(url, Frame::Embedded), expected, "{url}");
        }
    }
}
