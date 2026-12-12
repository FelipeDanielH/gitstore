use crate::backend::Repo;
use eframe::egui;
use std::collections::HashSet;
use windows::Win32::{
    Foundation::HWND,
    Graphics::Gdi::{
        CombineRgn, CreateRectRgn, DeleteObject, HGDIOBJ, HRGN, RGN_DIFF, SetWindowRgn,
    },
    UI::Input::KeyboardAndMouse::EnableWindow,
};
use wry::{
    NewWindowResponse, Rect, WebView, WebViewBuilder, WebViewExtWindows,
    dpi::{PhysicalPosition, PhysicalSize},
};

const STYLE: &str = include_str!("readme.css");

pub fn document(repo: &Repo, markup: &str) -> Option<String> {
    if markup.trim().is_empty() || markup.len() > 1_000_000 {
        return None;
    }
    let base = url::Url::parse(&format!("{}/blob/HEAD/", repo.url())).ok()?;
    let clean = ammonia::Builder::default()
        .add_tags(["g-emoji", "details", "summary", "picture"])
        .add_generic_attributes(["class", "dir", "id", "tabindex", "role", "aria-label"])
        .url_schemes(HashSet::from(["https", "http", "mailto"]))
        .url_relative(ammonia::UrlRelative::RewriteWithBase(base))
        .clean(markup)
        .to_string();
    Some(format!(
        r#"<!doctype html>
<html lang="es">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="color-scheme" content="dark">
<meta name="referrer" content="no-referrer">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src https:; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'">
<title>README · Gitstore</title>
<style>{STYLE}</style>
</head>
<body>
<main><section class="reader" aria-labelledby="reader-title">
<header class="reader-header"><span id="reader-title">README</span></header>
<div class="document">{clean}</div>
</section></main>
</body>
</html>"#
    ))
}

#[derive(Default)]
pub struct Reader {
    view: Option<WebView>,
    last_document: String,
    bounds: Option<Rect>,
    cutouts: Vec<[i32; 4]>,
    input_blocked: bool,
    visible: bool,
    failed: bool,
}

impl Reader {
    pub fn available(&self) -> bool {
        !self.failed
    }

    pub fn display(
        &mut self,
        frame: &eframe::Frame,
        ctx: &egui::Context,
        area: Option<(egui::Rect, &str)>,
        overlays: &[egui::Rect],
    ) {
        if let Err(err) = self.present(frame, ctx, area, overlays) {
            self.view = None;
            self.failed = true;
            eprintln!("Vista HTML del README: {err}");
            ctx.request_repaint();
        }
    }

    fn present(
        &mut self,
        frame: &eframe::Frame,
        ctx: &egui::Context,
        area: Option<(egui::Rect, &str)>,
        overlays: &[egui::Rect],
    ) -> wry::Result<()> {
        let Some((rect, html)) =
            area.filter(|(rect, _)| rect.width() > 10.0 && rect.height() > 10.0)
        else {
            if self.visible {
                if let Some(view) = &self.view {
                    view.set_visible(false)?;
                }
                self.visible = false;
            }
            return Ok(());
        };
        if self.failed {
            return Ok(());
        }
        let scale = ctx.pixels_per_point();
        let position = PhysicalPosition::new(
            (rect.min.x * scale).round() as i32,
            (rect.min.y * scale).round() as i32,
        );
        let size = PhysicalSize::new(
            (rect.width() * scale).round() as u32,
            (rect.height() * scale).round() as u32,
        );
        let bounds = Rect {
            position: position.into(),
            size: size.into(),
        };
        let bounds_changed = self.bounds != Some(bounds);

        if let Some(view) = &self.view {
            if bounds_changed {
                view.set_bounds(bounds)?;
            }
            if self.last_document != html {
                view.load_html(html)?;
                self.last_document = html.to_owned();
            }
        } else {
            let same_window = ctx.clone();
            let new_window = ctx.clone();
            let view = WebViewBuilder::new()
                .with_bounds(bounds)
                .with_background_color((13, 21, 33, 255))
                .with_focused(false)
                .with_visible(false)
                .with_incognito(true)
                .with_javascript_disabled()
                .with_navigation_handler(move |url| {
                    // WebView2 can report NavigateToString as an inline HTML navigation.
                    // The sanitizer prevents README links from using the data scheme.
                    if url == "about:blank"
                        || url.starts_with("about:blank#")
                        || url.starts_with("data:text/html;")
                        || url.starts_with("data:text/html,")
                    {
                        true
                    } else {
                        open_link(&same_window, &url);
                        false
                    }
                })
                .with_new_window_req_handler(move |url, _| {
                    open_link(&new_window, &url);
                    NewWindowResponse::Deny
                })
                .with_html(html)
                .build_as_child(frame)?;
            self.last_document = html.to_owned();
            self.view = Some(view);
        }
        self.bounds = Some(bounds);
        let view = self.view.as_ref().expect("WebView present");
        let blocked = !overlays.is_empty();
        if blocked != self.input_blocked {
            // Only disable the hosted browser, leaving the parent available to the dialog.
            let _ = unsafe { EnableWindow(view.hwnd(), !blocked) };
            self.input_blocked = blocked;
        }
        let mut cutouts: Vec<_> = overlays
            .iter()
            .filter_map(|rect| local_cutout(*rect, scale, position, size))
            .collect();
        cutouts.sort_unstable();
        if cutouts != self.cutouts || (bounds_changed && !cutouts.is_empty()) {
            if !clip_webview(view.hwnd(), size, &cutouts) {
                // Keep the document loaded so closing the dialog restores its scroll position.
                view.set_visible(false)?;
                self.visible = false;
                self.bounds = None;
                return Ok(());
            }
            self.cutouts = cutouts;
        }
        if !self.visible {
            view.set_visible(true)?;
            self.visible = true;
        }
        Ok(())
    }
}

fn local_cutout(
    rect: egui::Rect,
    scale: f32,
    origin: PhysicalPosition<i32>,
    size: PhysicalSize<u32>,
) -> Option<[i32; 4]> {
    let left = ((rect.min.x * scale).floor() as i32 - origin.x).clamp(0, size.width as i32);
    let top = ((rect.min.y * scale).floor() as i32 - origin.y).clamp(0, size.height as i32);
    let right = ((rect.max.x * scale).ceil() as i32 - origin.x).clamp(0, size.width as i32);
    let bottom = ((rect.max.y * scale).ceil() as i32 - origin.y).clamp(0, size.height as i32);
    (right > left && bottom > top).then_some([left, top, right, bottom])
}

struct Region(HRGN);

impl Region {
    fn new([left, top, right, bottom]: [i32; 4]) -> Option<Self> {
        let handle = unsafe { CreateRectRgn(left, top, right, bottom) };
        (!handle.is_invalid()).then(|| Self(handle))
    }
}

impl Drop for Region {
    fn drop(&mut self) {
        let _ = unsafe { DeleteObject(HGDIOBJ(self.0.0)) };
    }
}

fn clip_webview(hwnd: HWND, size: PhysicalSize<u32>, cutouts: &[[i32; 4]]) -> bool {
    // A child HWND paints over egui. Leave the README alive and let the parent draw
    // only the dialog rectangles above it.
    if cutouts.is_empty() {
        return unsafe { SetWindowRgn(hwnd, None, true) } != 0;
    }
    let Some(visible) = Region::new([0, 0, size.width as i32, size.height as i32]) else {
        return false;
    };
    for &rect in cutouts {
        let Some(hole) = Region::new(rect) else {
            return false;
        };
        if unsafe { CombineRgn(Some(visible.0), Some(visible.0), Some(hole.0), RGN_DIFF) }.0 == 0 {
            return false;
        }
    }
    if unsafe { SetWindowRgn(hwnd, Some(visible.0), true) } == 0 {
        return false;
    }
    // Windows owns the region after SetWindowRgn succeeds.
    std::mem::forget(visible);
    true
}

fn open_link(ctx: &egui::Context, url: &str) {
    if url::Url::parse(url).is_ok_and(|url| matches!(url.scheme(), "https" | "http" | "mailto")) {
        ctx.open_url(egui::OpenUrl::new_tab(url));
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dialog_cutouts_are_clipped_to_the_readme_at_scaled_dpi() {
        let origin = PhysicalPosition::new(400, 250);
        let size = PhysicalSize::new(500, 300);
        let rect = egui::Rect::from_min_max(egui::pos2(200.0, 160.0), egui::pos2(450.0, 300.0));
        assert_eq!(
            local_cutout(rect, 1.25, origin, size),
            Some([0, 0, 163, 125])
        );
        let outside = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(100.0, 100.0));
        assert_eq!(local_cutout(outside, 1.25, origin, size), None);
    }

    #[test]
    fn preserves_readme_structure_but_filters_active_content() {
        let repo: Repo = serde_json::from_str(r#"{"id":1,"name":"example","owner":{"login":"owner"},"private":false,"default_branch":"main"}"#).unwrap();
        let rendered = document(&repo, r#"<h1>👋 Título</h1><pre><code><span class="pl-c1">cargo</span></code></pre><a href="docs/guide.md">Guía</a><img src="https://example.org/img.png" onerror="bad()"><script>alert(1)</script><a href="javascript:bad()">Activo</a>"#).unwrap();
        assert!(rendered.contains("👋 Título"));
        assert!(rendered.contains("class=\"pl-c1\""));
        assert!(rendered.contains("https://github.com/owner/example/blob/HEAD/docs/guide.md"));
        assert!(rendered.contains("src=\"https://example.org/img.png\""));
        assert!(!rendered.contains("onerror"));
        assert!(!rendered.contains("javascript:"));
        assert!(!rendered.contains("alert(1)"));
    }
}
