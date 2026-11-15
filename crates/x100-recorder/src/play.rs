//! Playing the steps: each is done the way a person does it, typing a key at a time and marking
//! where a click lands, with a frame of the page after it, held long enough to read.

use std::time::Duration;

use chromiumoxide::browser::Browser;
use chromiumoxide::cdp::browser_protocol::page::CaptureScreenshotFormat;
use chromiumoxide::element::Element;
use chromiumoxide::layout::Point;
use chromiumoxide::page::{Page, ScreenshotParams};
use x100_core::evidence::Step;

/// A screenshot, as PNG, and how long the GIF shows it.
pub(crate) struct Frame {
    pub png: Vec<u8>,
    pub hold: Duration,
}

/// How long a selector may take to appear.
const FIND: Duration = Duration::from_secs(3);
/// After an action, for the page to answer it.
const SETTLE: Duration = Duration::from_millis(400);
/// A typing step shows at most this many frames, so a long text types in chunks.
const TYPED_FRAMES: usize = 24;

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

pub(crate) async fn play(
    browser: &Browser,
    origin: &str,
    url: &str,
    steps: &[Step],
) -> Result<Vec<Frame>, String> {
    let page = browser
        .new_page(url)
        .await
        .map_err(|e| format!("{url} could not be opened: {e}"))?;
    page.wait_for_navigation()
        .await
        .map_err(|e| format!("{url} did not load: {e}"))?;
    tokio::time::sleep(SETTLE).await;
    let mut frames = Vec::new();
    snap(&page, &mut frames, ms(1200)).await?;
    for (n, step) in steps.iter().enumerate() {
        let at = |e: String| format!("step {} ({}): {e}", n + 1, step.describe());
        one(&page, origin, step, &mut frames).await.map_err(at)?;
    }
    if let Some(last) = frames.last_mut() {
        last.hold += ms(1800);
    }
    Ok(frames)
}

async fn one(
    page: &Page,
    origin: &str,
    step: &Step,
    frames: &mut Vec<Frame>,
) -> Result<(), String> {
    match step {
        Step::Click(selector) => {
            let el = find(page, selector).await?;
            let _ = el.scroll_into_view().await;
            let point = el.clickable_point().await.map_err(|e| e.to_string())?;
            mark(page, point).await;
            snap(page, frames, ms(450)).await?;
            unmark(page).await;
            el.click().await.map_err(|e| e.to_string())?;
            tokio::time::sleep(SETTLE).await;
            snap(page, frames, ms(1000)).await
        }
        Step::Type { into, text } => {
            let el = find(page, into).await?;
            el.click().await.map_err(|e| e.to_string())?;
            let chars: Vec<char> = text.chars().collect();
            let chunk = chars.len().div_ceil(TYPED_FRAMES).max(1);
            for part in chars.chunks(chunk) {
                let part: String = part.iter().collect();
                el.type_str(&part).await.map_err(|e| e.to_string())?;
                snap(page, frames, ms(110)).await?;
            }
            if let Some(last) = frames.last_mut() {
                last.hold = ms(700);
            }
            Ok(())
        }
        Step::Press(key) => {
            let target = match page.find_element(":focus").await {
                Ok(el) => el,
                Err(_) => find(page, "body").await?,
            };
            target.press_key(key).await.map_err(|e| e.to_string())?;
            tokio::time::sleep(SETTLE).await;
            snap(page, frames, ms(1000)).await
        }
        Step::Wait(n) => {
            tokio::time::sleep(ms(u64::from(*n))).await;
            snap(page, frames, ms(700)).await
        }
        Step::Visit(path) => {
            let url = format!("{origin}{path}");
            page.goto(url.as_str())
                .await
                .map_err(|e| format!("{url} could not be opened: {e}"))?;
            tokio::time::sleep(SETTLE).await;
            snap(page, frames, ms(1200)).await
        }
    }
}

async fn find(page: &Page, selector: &str) -> Result<Element, String> {
    let until = tokio::time::Instant::now() + FIND;
    loop {
        match page.find_element(selector).await {
            Ok(el) => return Ok(el),
            Err(_) if tokio::time::Instant::now() < until => {
                tokio::time::sleep(ms(100)).await;
            }
            Err(_) => return Err(format!("nothing on the page matches {selector}")),
        }
    }
}

async fn snap(page: &Page, frames: &mut Vec<Frame>, hold: Duration) -> Result<(), String> {
    let png = page
        .screenshot(
            ScreenshotParams::builder()
                .format(CaptureScreenshotFormat::Png)
                .build(),
        )
        .await
        .map_err(|e| format!("the page could not be captured: {e}"))?;
    frames.push(Frame { png, hold });
    Ok(())
}

const MARK: &str = "__x100_click";

/// A ring where the click lands, drawn over the page for one frame.
async fn mark(page: &Page, at: Point) {
    let js = format!(
        "(() => {{ const d = document.createElement('div'); d.id = '{MARK}'; \
         d.style.cssText = 'position:fixed;left:{x}px;top:{y}px;width:28px;height:28px;\
         margin:-14px 0 0 -14px;border:3px solid #ff3b6b;border-radius:50%;\
         background:rgba(255,59,107,.18);z-index:2147483647;pointer-events:none'; \
         document.documentElement.appendChild(d); }})()",
        x = at.x,
        y = at.y
    );
    let _ = page.evaluate(js).await;
}

async fn unmark(page: &Page) {
    let js = format!("document.getElementById('{MARK}')?.remove()");
    let _ = page.evaluate(js).await;
}
