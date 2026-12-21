//! Optional Chromium browser backend. The caller must gate this module on the
//! `browser` Cargo feature. Chromium remains an external runtime dependency.
use std::sync::Arc;
use std::time::Duration;

use base64::{Engine, engine::general_purpose::STANDARD};
use chromiumoxide::{Browser, BrowserConfig, Page, layout::Point, page::ScreenshotParams};
use futures_util::StreamExt;
use serde_json::{Value, json};
use tokio::{sync::Mutex, task::JoinHandle, time::timeout};

const ACTION_TIMEOUT: Duration = Duration::from_secs(15);
const LOCATOR_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_SCREENSHOT_BYTES: usize = 8 * 1024 * 1024;

pub fn validate_url(url: &str) -> Result<(), String> {
    let parsed: axum::http::Uri = url.parse().map_err(|_| "invalid browser URL".to_string())?;
    if !matches!(parsed.scheme_str(), Some("http" | "https")) || parsed.host().is_none() {
        return Err("Only http:// and https:// URLs are allowed".into());
    }
    Ok(())
}

struct RunningBrowser {
    browser: Browser,
    page: Page,
    _handler: JoinHandle<()>,
}

/// One lazily-started, serialized browser session per sandbox process.
#[derive(Clone, Default)]
pub struct BrowserSession {
    inner: Arc<Mutex<Option<RunningBrowser>>>,
    operations: Arc<Mutex<()>>,
}

impl BrowserSession {
    fn config() -> Result<BrowserConfig, String> {
        let mut builder = BrowserConfig::builder();
        if let Some(path) = std::env::var_os("SANDBOX_CHROME_PATH") {
            let path = std::path::PathBuf::from(path);
            if !path.is_file() {
                return Err(format!(
                    "SANDBOX_CHROME_PATH is not a file: {}",
                    path.display()
                ));
            }
            builder = builder.chrome_executable(path);
        }
        // Some containerized CI hosts disable unprivileged user namespaces,
        // preventing Chromium's Linux sandbox from starting. Keep the less
        // secure mode explicitly opt-in so production deployments retain
        // Chromium's normal sandbox by default.
        if std::env::var("SANDBOX_CHROME_NO_SANDBOX").as_deref() == Ok("1") {
            builder = builder.no_sandbox();
        }
        builder
            .new_headless_mode()
            .window_size(1280, 800)
            .build()
            .map_err(|e| format!("could not locate Chrome or Chromium: {e}"))
    }

    async fn page(&self) -> Result<Page, String> {
        let mut guard = self.inner.lock().await;
        if guard.is_none() {
            let config = Self::config()?;
            let (browser, mut handler) = timeout(ACTION_TIMEOUT, Browser::launch(config))
                .await
                .map_err(|_| "Chromium launch timed out".to_string())?
                .map_err(|e| format!("could not start Chrome or Chromium: {e}"))?;
            let handler_task = tokio::spawn(async move {
                while let Some(event) = handler.next().await {
                    if event.is_err() {
                        break;
                    }
                }
            });
            let page = timeout(ACTION_TIMEOUT, browser.new_page("about:blank"))
                .await
                .map_err(|_| "Chromium page creation timed out".to_string())?
                .map_err(|e| format!("could not create Chromium page: {e}"))?;
            *guard = Some(RunningBrowser {
                browser,
                page,
                _handler: handler_task,
            });
        }
        guard
            .as_ref()
            .map(|session| session.page.clone())
            .ok_or_else(|| "browser session unavailable".to_string())
    }

    async fn current_url(page: &Page) -> String {
        // Chromium's target metadata can lag after same-document navigation
        // (for example, SPA code calling history.replaceState). Read the live
        // page location first so click results and browser-panel status match
        // what the page actually displays.
        let live_url = page
            .evaluate_expression("window.location.href")
            .await
            .ok()
            .and_then(|result| result.into_value::<String>().ok())
            .filter(|url| !url.is_empty());
        if let Some(url) = live_url {
            return url;
        }
        page.url().await.ok().flatten().unwrap_or_default()
    }

    /// Starts the configured browser before advertising the capability. A
    /// failed launch is non-fatal to the sandbox process; callers can omit
    /// browser capability and tools while still serving file/MCP operations.
    pub async fn initialize(&self) -> Result<(), String> {
        self.page().await.map(|_| ())
    }

    pub async fn navigate(&self, url: &str) -> Result<Value, String> {
        let _operation = self.operations.lock().await;
        validate_url(url)?;
        let page = self.page().await?;
        timeout(ACTION_TIMEOUT, page.goto(url))
            .await
            .map_err(|_| "browser navigation timed out".to_string())?
            .map_err(|e| e.to_string())?;
        let title = page.get_title().await.ok().flatten().unwrap_or_default();
        Ok(json!({"url": Self::current_url(&page).await, "title": title}))
    }

    async fn find(&self, selector: &str) -> Result<(Page, chromiumoxide::Element), String> {
        let page = self.page().await?;
        let deadline = tokio::time::Instant::now() + LOCATOR_TIMEOUT;
        loop {
            match page.find_element(selector).await {
                Ok(element) => return Ok((page, element)),
                Err(error) if tokio::time::Instant::now() < deadline => {
                    let _ = error;
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
                Err(error) => return Err(format!("browser element not found: {error}")),
            }
        }
    }

    pub async fn click(&self, selector: &str) -> Result<Value, String> {
        let _operation = self.operations.lock().await;
        let (page, element) = self.find(selector).await?;
        timeout(ACTION_TIMEOUT, element.click())
            .await
            .map_err(|_| "browser click timed out".to_string())?
            .map_err(|e| e.to_string())?;
        Ok(json!({"clicked":selector,"url":Self::current_url(&page).await}))
    }

    pub async fn click_at(&self, x: i64, y: i64) -> Result<Value, String> {
        let _operation = self.operations.lock().await;
        if !(0..=10000).contains(&x) || !(0..=10000).contains(&y) {
            return Err("browser coordinates must be between 0 and 10000".into());
        }
        let page = self.page().await?;
        timeout(ACTION_TIMEOUT, page.click(Point::new(x as f64, y as f64)))
            .await
            .map_err(|_| "browser coordinate click timed out".to_string())?
            .map_err(|e| e.to_string())?;
        Ok(json!({"x":x,"y":y,"url":Self::current_url(&page).await}))
    }

    pub async fn type_text(&self, selector: &str, text: &str) -> Result<Value, String> {
        let _operation = self.operations.lock().await;
        if text.chars().count() > 4000 {
            return Err("text exceeds 4000 characters".into());
        }
        let (_page, element) = self.find(selector).await?;
        timeout(ACTION_TIMEOUT, async {
            element.click().await?;
            let selected = element
                .call_js_fn(
                    "function() { this.focus(); if (typeof this.select === 'function') { try { this.select(); return true; } catch (_) {} } if (this.isContentEditable) { const selection = window.getSelection(); if (!selection) return false; const range = document.createRange(); range.selectNodeContents(this); selection.removeAllRanges(); selection.addRange(range); return true; } return false; }",
                    true,
                )
                .await?;
            if selected.result.value.as_ref().and_then(Value::as_bool) != Some(true) {
                return Err(chromiumoxide::error::CdpError::msg(
                    "target is not a selectable text input or editable element",
                ));
            }
            element.type_str(text).await
        })
        .await
        .map_err(|_| "browser typing timed out".to_string())?
        .map_err(|e| e.to_string())?;
        Ok(json!({"typed":selector,"length":text.chars().count()}))
    }

    pub async fn type_active(&self, text: &str, submit: bool) -> Result<Value, String> {
        let _operation = self.operations.lock().await;
        if text.is_empty() || text.chars().count() > 4000 {
            return Err("text length must be 1 to 4000 characters".into());
        }
        let (_page, element) = self.find(":focus").await?;
        timeout(ACTION_TIMEOUT, async {
            element.type_str(text).await?;
            if submit {
                element.press_key("Enter").await?;
            }
            Ok::<_, chromiumoxide::error::CdpError>(())
        })
        .await
        .map_err(|_| "browser typing timed out".to_string())?
        .map_err(|e| e.to_string())?;
        Ok(
            json!({"length":text.chars().count(),"submitted":submit,"url":Self::current_url(&_page).await}),
        )
    }

    pub async fn press_key(&self, key: &str) -> Result<Value, String> {
        let _operation = self.operations.lock().await;
        if key.is_empty() || key.len() > 64 {
            return Err("key length must be 1 to 64 bytes".into());
        }
        let (page, element) = self.find(":focus").await?;
        timeout(ACTION_TIMEOUT, element.press_key(key))
            .await
            .map_err(|_| "browser key press timed out".to_string())?
            .map_err(|e| e.to_string())?;
        Ok(json!({"key":key,"url":Self::current_url(&page).await}))
    }

    pub async fn scroll(&self, dx: i64, dy: i64) -> Result<Value, String> {
        let _operation = self.operations.lock().await;
        if !(-5000..=5000).contains(&dx) || !(-5000..=5000).contains(&dy) {
            return Err("scroll deltas must be between -5000 and 5000".into());
        }
        let page = self.page().await?;
        let script = format!("window.scrollBy({dx},{dy})");
        timeout(ACTION_TIMEOUT, page.evaluate_expression(script))
            .await
            .map_err(|_| "browser scroll timed out".to_string())?
            .map_err(|e| e.to_string())?;
        Ok(json!({"delta_x":dx,"delta_y":dy}))
    }

    async fn history(&self, direction: i32) -> Result<Value, String> {
        let _operation = self.operations.lock().await;
        let page = self.page().await?;
        let previous_url = Self::current_url(&page).await;
        let _ = timeout(
            ACTION_TIMEOUT,
            page.evaluate_expression(format!("history.go({direction})")),
        )
        .await
        .map_err(|_| "browser history navigation timed out".to_string())?
        .map_err(|e| e.to_string())?;
        // `history.go()` schedules a browser navigation and its evaluation
        // resolves before Chromium updates the location. Wait for the URL to
        // change so callers receive the destination, not the stale URL.
        let navigation_deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        let mut current_url = previous_url.clone();
        while current_url == previous_url && tokio::time::Instant::now() < navigation_deadline {
            tokio::time::sleep(Duration::from_millis(20)).await;
            current_url = Self::current_url(&page).await;
        }
        Ok(json!({"url":current_url}))
    }
    pub async fn back(&self) -> Result<Value, String> {
        self.history(-1).await
    }
    pub async fn forward(&self) -> Result<Value, String> {
        self.history(1).await
    }

    pub async fn screenshot(&self, full_page: bool, max_dim: Option<u32>) -> Result<Value, String> {
        let _operation = self.operations.lock().await;
        if max_dim.is_some_and(|d| !(128..=4096).contains(&d)) {
            return Err("max_dim must be between 128 and 4096".into());
        }
        let page = self.page().await?;
        let params = ScreenshotParams::builder().full_page(full_page).build();
        let mut png = timeout(ACTION_TIMEOUT, page.screenshot(params))
            .await
            .map_err(|_| "browser screenshot timed out".to_string())?
            .map_err(|e| e.to_string())?;
        if let Some(max_dim) = max_dim {
            let image = image::load_from_memory(&png)
                .map_err(|e| format!("could not decode browser screenshot: {e}"))?;
            if image.width().max(image.height()) > max_dim {
                let thumbnail = image.thumbnail(max_dim, max_dim);
                let mut resized = std::io::Cursor::new(Vec::new());
                thumbnail
                    .write_to(&mut resized, image::ImageFormat::Png)
                    .map_err(|e| format!("could not resize browser screenshot: {e}"))?;
                png = resized.into_inner();
            }
        }
        if png.len() > MAX_SCREENSHOT_BYTES {
            return Err("browser screenshot exceeds 8 MiB limit".into());
        }
        Ok(
            json!({"media_type":"image/png","data":STANDARD.encode(png),"url":Self::current_url(&page).await}),
        )
    }

    pub async fn close(&self) {
        let _operation = self.operations.lock().await;
        if let Some(mut session) = self.inner.lock().await.take() {
            let _ = session.browser.close().await;
            session._handler.abort();
        }
    }
}
