use crate::backend::Repo;
use eframe::egui;
use std::collections::HashSet;
use wry::{
    NewWindowResponse, Rect, WebView, WebViewBuilder,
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
    ) {
        if let Err(err) = self.present(frame, ctx, area) {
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
        let bounds = Rect {
            position: PhysicalPosition::new(
                (rect.min.x * scale).round() as i32,
                (rect.min.y * scale).round() as i32,
            )
            .into(),
            size: PhysicalSize::new(
                (rect.width() * scale).round() as u32,
                (rect.height() * scale).round() as u32,
            )
            .into(),
        };

        if let Some(view) = &self.view {
            if self.bounds != Some(bounds) {
                view.set_bounds(bounds)?;
            }
            if self.last_document != html {
                view.load_html(html)?;
                self.last_document = html.to_owned();
            }
            if !self.visible {
                view.set_visible(true)?;
            }
        } else {
            let same_window = ctx.clone();
            let new_window = ctx.clone();
            let view = WebViewBuilder::new()
                .with_bounds(bounds)
                .with_background_color((13, 21, 33, 255))
                .with_focused(false)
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
        self.visible = true;
        Ok(())
    }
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
