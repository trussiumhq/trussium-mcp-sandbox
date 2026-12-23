//! Optional native desktop automation backend. The caller must gate this
//! module on the `desktop` Cargo feature.

use std::process::Command;
use std::sync::Arc;

use base64::{Engine, engine::general_purpose::STANDARD};
use enigo::{Axis, Button, Coordinate, Direction, Enigo, Key, Keyboard, Mouse, Settings};
use image::DynamicImage;
use serde_json::{Value, json};
use tokio::sync::Mutex;
use xcap::{Monitor, Window};

const MAX_SCREENSHOT_BYTES: usize = 8 * 1024 * 1024;

/// Serialized native desktop session using `xcap` for screen capture and
/// `enigo` for mouse/keyboard input.
#[derive(Clone, Default)]
pub struct DesktopSession {
    operations: Arc<Mutex<()>>,
}

impl DesktopSession {
    pub async fn list_windows(&self) -> Result<Value, String> {
        tokio::task::spawn_blocking(list_windows_blocking)
            .await
            .map_err(|e| format!("window listing task failed: {e}"))?
    }

    pub async fn focus_app(&self, app_name: &str) -> Result<Value, String> {
        let name = app_name.to_string();
        if name.trim().is_empty()
            || name.chars().count() > 256
            || name.chars().any(char::is_control)
        {
            return Err("app_name must contain 1 to 256 non-control characters".into());
        }
        tokio::task::spawn_blocking(move || focus_app_blocking(&name))
            .await
            .map_err(|e| format!("application focus task failed: {e}"))?
    }

    pub async fn screenshot(&self, max_dim: Option<u32>) -> Result<Value, String> {
        let _operation = self.operations.lock().await;
        let effective_max_dim = resolve_max_dim(max_dim)?;
        tokio::task::spawn_blocking(move || capture_screenshot_blocking(effective_max_dim))
            .await
            .map_err(|e| format!("desktop screenshot task failed: {e}"))?
    }

    pub async fn click(&self, x: i32, y: i32, button: &str, clicks: u32) -> Result<Value, String> {
        let _operation = self.operations.lock().await;
        if !(0..=10000).contains(&x) || !(0..=10000).contains(&y) {
            return Err("desktop coordinates must be between 0 and 10000".into());
        }
        if !(1..=3).contains(&clicks) {
            return Err("clicks must be between 1 and 3".into());
        }
        let parsed_button = parse_button(button)?;
        let button_name = button.to_string();
        tokio::task::spawn_blocking(move || {
            let mut enigo = Enigo::new(&Settings::default())
                .map_err(|e| format!("desktop input init failed: {e}"))?;
            enigo
                .move_mouse(x, y, Coordinate::Abs)
                .map_err(|e| format!("desktop mouse move failed: {e}"))?;
            for _ in 0..clicks {
                enigo
                    .button(parsed_button, Direction::Click)
                    .map_err(|e| format!("desktop click failed: {e}"))?;
            }
            Ok::<_, String>(json!({
                "x": x,
                "y": y,
                "button": button_name,
                "clicks": clicks,
            }))
        })
        .await
        .map_err(|e| format!("desktop click task failed: {e}"))?
    }

    pub async fn type_text(&self, text: &str) -> Result<Value, String> {
        let _operation = self.operations.lock().await;
        let char_count = text.chars().count();
        if char_count == 0 || char_count > 4000 {
            return Err("text length must be 1 to 4000 characters".into());
        }
        let owned = text.to_string();
        tokio::task::spawn_blocking(move || {
            let mut enigo = Enigo::new(&Settings::default())
                .map_err(|e| format!("desktop input init failed: {e}"))?;
            enigo
                .text(&owned)
                .map_err(|e| format!("desktop type failed: {e}"))?;
            Ok::<_, String>(json!({ "typed_length": char_count }))
        })
        .await
        .map_err(|e| format!("desktop type task failed: {e}"))?
    }

    pub async fn hotkey(&self, keys: Vec<String>) -> Result<Value, String> {
        let _operation = self.operations.lock().await;
        if keys.is_empty() || keys.len() > 5 {
            return Err("keys must contain between 1 and 5 items".into());
        }
        let parsed: Vec<Key> = keys
            .iter()
            .map(|k| parse_key(k))
            .collect::<Result<_, _>>()?;
        let keys_json = keys.clone();
        tokio::task::spawn_blocking(move || {
            let mut enigo = Enigo::new(&Settings::default())
                .map_err(|e| format!("desktop input init failed: {e}"))?;
            let (modifiers, main_key) = parsed.split_at(parsed.len() - 1);
            for key in modifiers {
                enigo
                    .key(*key, Direction::Press)
                    .map_err(|e| format!("desktop hotkey press failed: {e}"))?;
            }
            let click_res = enigo
                .key(main_key[0], Direction::Click)
                .map_err(|e| format!("desktop hotkey click failed: {e}"));
            for key in modifiers.iter().rev() {
                let _ = enigo.key(*key, Direction::Release);
            }
            click_res?;
            Ok::<_, String>(json!({ "keys": keys_json }))
        })
        .await
        .map_err(|e| format!("desktop hotkey task failed: {e}"))?
    }

    pub async fn scroll(&self, delta_x: i32, delta_y: i32) -> Result<Value, String> {
        let _operation = self.operations.lock().await;
        if !(-5000..=5000).contains(&delta_x) || !(-5000..=5000).contains(&delta_y) {
            return Err("scroll deltas must be between -5000 and 5000".into());
        }
        tokio::task::spawn_blocking(move || {
            let mut enigo = Enigo::new(&Settings::default())
                .map_err(|e| format!("desktop input init failed: {e}"))?;
            if delta_y != 0 {
                enigo
                    .scroll(delta_y, Axis::Vertical)
                    .map_err(|e| format!("desktop vertical scroll failed: {e}"))?;
            }
            if delta_x != 0 {
                enigo
                    .scroll(delta_x, Axis::Horizontal)
                    .map_err(|e| format!("desktop horizontal scroll failed: {e}"))?;
            }
            Ok::<_, String>(json!({ "delta_x": delta_x, "delta_y": delta_y }))
        })
        .await
        .map_err(|e| format!("desktop scroll task failed: {e}"))?
    }
}

fn list_windows_blocking() -> Result<Value, String> {
    let windows = Window::all().map_err(|e| format!("failed to enumerate desktop windows: {e}"))?;
    let names: Vec<String> = windows
        .iter()
        .filter_map(|window| {
            let title = window.title().ok().filter(|value| !value.trim().is_empty());
            let app = window
                .app_name()
                .ok()
                .filter(|value| !value.trim().is_empty());
            match (app, title) {
                (Some(app), Some(title)) => Some(format!("{app}: {title}")),
                (Some(app), None) => Some(app),
                (None, Some(title)) => Some(title),
                (None, None) => None,
            }
        })
        .collect();
    Ok(json!({"windows": names, "os": std::env::consts::OS}))
}

fn focus_app_blocking(app_name: &str) -> Result<Value, String> {
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut command = Command::new("open");
        command.args(["-a", app_name]);
        command
    };
    #[cfg(target_os = "windows")]
    let mut command = {
        let mut command = Command::new("powershell");
        command.args([
            "-NoProfile",
            "-Command",
            "$ws = New-Object -ComObject WScript.Shell; if (-not $ws.AppActivate($env:TRUSSIUM_APP_NAME)) { exit 1 }",
        ]);
        command.env("TRUSSIUM_APP_NAME", app_name);
        command
    };
    #[cfg(target_os = "linux")]
    let mut command = {
        if std::env::var("XDG_SESSION_TYPE")
            .is_ok_and(|value| value.eq_ignore_ascii_case("wayland"))
        {
            let mut command = Command::new("swaymsg");
            command.args([sway_app_id_criteria(app_name), "focus".to_string()]);
            command
        } else {
            let mut command = Command::new("wmctrl");
            command.args(["-a", app_name]);
            command
        }
    };
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    return Err("native application focus is unsupported on this operating system".into());

    let output = command
        .output()
        .map_err(|e| format!("could not start native application focus command: {e}"))?;
    if !output.status.success() {
        let error = String::from_utf8_lossy(&output.stderr);
        return Err(format!("native application focus failed: {}", error.trim()));
    }
    Ok(json!({"focused": app_name, "os": std::env::consts::OS}))
}

#[cfg(target_os = "linux")]
fn sway_app_id_criteria(app_name: &str) -> String {
    let escaped = app_name
        .chars()
        .flat_map(|ch| match ch {
            '\\' | '"' | '[' | ']' | '*' | '^' | '$' | '.' | '+' | '?' | '(' | ')' | '{' | '}'
            | '|' => vec!['\\', ch],
            _ => vec![ch],
        })
        .collect::<String>();
    format!("[app_id=\"^{escaped}$\"]")
}

fn resolve_max_dim(max_dim: Option<u32>) -> Result<Option<u32>, String> {
    if let Some(dim) = max_dim {
        if !(64..=8192).contains(&dim) {
            return Err("max_dim must be between 64 and 8192".into());
        }
        return Ok(Some(dim));
    }
    match std::env::var("SCREENSHOT_MAX_DIM") {
        Ok(raw) if !raw.trim().is_empty() => {
            let parsed = raw
                .trim()
                .parse::<u32>()
                .map_err(|_| "SCREENSHOT_MAX_DIM must be a positive integer".to_string())?;
            if !(64..=8192).contains(&parsed) {
                return Err("SCREENSHOT_MAX_DIM must be between 64 and 8192".into());
            }
            Ok(Some(parsed))
        }
        _ => Ok(None),
    }
}

fn capture_screenshot_blocking(max_dim: Option<u32>) -> Result<Value, String> {
    let monitors = Monitor::all().map_err(|e| format!("failed to enumerate monitors: {e}"))?;
    let monitor = monitors
        .iter()
        .find(|m| m.is_primary().unwrap_or(false))
        .or_else(|| monitors.first())
        .ok_or_else(|| "no desktop monitor found".to_string())?;
    let rgba = monitor
        .capture_image()
        .map_err(|e| format!("desktop screenshot capture failed: {e}"))?;
    let mut dyn_img = DynamicImage::ImageRgba8(rgba);
    if let Some(dim) = max_dim {
        if dyn_img.width().max(dyn_img.height()) > dim {
            dyn_img = dyn_img.thumbnail(dim, dim);
        }
    }
    let width = dyn_img.width();
    let height = dyn_img.height();
    let mut png = std::io::Cursor::new(Vec::new());
    dyn_img
        .write_to(&mut png, image::ImageFormat::Png)
        .map_err(|e| format!("could not encode desktop screenshot: {e}"))?;
    let png_bytes = png.into_inner();
    if png_bytes.len() > MAX_SCREENSHOT_BYTES {
        return Err("desktop screenshot exceeds 8 MiB limit".into());
    }
    Ok(json!({
        "image_base64": STANDARD.encode(png_bytes),
        "mime_type": "image/png",
        "width": width,
        "height": height,
    }))
}

pub(crate) fn parse_button(button: &str) -> Result<Button, String> {
    match button {
        "left" => Ok(Button::Left),
        "right" => Ok(Button::Right),
        "middle" => Ok(Button::Middle),
        _ => Err(format!("unsupported mouse button: {button}")),
    }
}

pub(crate) fn parse_key(key: &str) -> Result<Key, String> {
    let lower = key.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return Err("key must not be empty".into());
    }
    match lower.as_str() {
        "cmd" | "command" | "meta" | "super" | "win" | "windows" => Ok(Key::Meta),
        "ctrl" | "control" => Ok(Key::Control),
        "alt" | "option" | "opt" => Ok(Key::Alt),
        "shift" => Ok(Key::Shift),
        "enter" | "return" => Ok(Key::Return),
        "tab" => Ok(Key::Tab),
        "space" => Ok(Key::Space),
        "esc" | "escape" => Ok(Key::Escape),
        "backspace" => Ok(Key::Backspace),
        "delete" | "del" => Ok(Key::Delete),
        "up" | "arrowup" => Ok(Key::UpArrow),
        "down" | "arrowdown" => Ok(Key::DownArrow),
        "left" | "arrowleft" => Ok(Key::LeftArrow),
        "right" | "arrowright" => Ok(Key::RightArrow),
        "home" => Ok(Key::Home),
        "end" => Ok(Key::End),
        "pageup" | "page_up" => Ok(Key::PageUp),
        "pagedown" | "page_down" => Ok(Key::PageDown),
        "capslock" | "caps_lock" => Ok(Key::CapsLock),
        "f1" => Ok(Key::F1),
        "f2" => Ok(Key::F2),
        "f3" => Ok(Key::F3),
        "f4" => Ok(Key::F4),
        "f5" => Ok(Key::F5),
        "f6" => Ok(Key::F6),
        "f7" => Ok(Key::F7),
        "f8" => Ok(Key::F8),
        "f9" => Ok(Key::F9),
        "f10" => Ok(Key::F10),
        "f11" => Ok(Key::F11),
        "f12" => Ok(Key::F12),
        _ => {
            let mut chars = key.chars();
            match (chars.next(), chars.next()) {
                (Some(ch), None) => Ok(Key::Unicode(ch)),
                _ => Err(format!("unsupported key: {key}")),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_key_handles_modifiers_special_keys_and_chars() {
        assert_eq!(parse_key("cmd").unwrap(), Key::Meta);
        assert_eq!(parse_key("CTRL").unwrap(), Key::Control);
        assert_eq!(parse_key("alt").unwrap(), Key::Alt);
        assert_eq!(parse_key("Shift").unwrap(), Key::Shift);
        assert_eq!(parse_key("enter").unwrap(), Key::Return);
        assert_eq!(parse_key("F5").unwrap(), Key::F5);
        assert_eq!(parse_key("s").unwrap(), Key::Unicode('s'));
        assert!(parse_key("").is_err());
        assert!(parse_key("unknown_key_name").is_err());
    }

    #[test]
    fn parse_button_validates_supported_buttons() {
        assert_eq!(parse_button("left").unwrap(), Button::Left);
        assert_eq!(parse_button("right").unwrap(), Button::Right);
        assert_eq!(parse_button("middle").unwrap(), Button::Middle);
        assert!(parse_button("side").is_err());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn sway_app_id_criteria_escapes_user_supplied_metacharacters() {
        assert_eq!(
            sway_app_id_criteria("browser\"] focus; exec evil"),
            "[app_id=\"^browser\\\"\\] focus; exec evil$\"]"
        );
    }
}
