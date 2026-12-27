//! Issue #135: the GPUI glue of the offline PDF export — the save
//! dialog, the background worker, and the success/error toasts.
//!
//! The flow: [`SlateApp::on_export_pdf`] (pdf_menu.rs) reaches
//! [`SlateApp::prompt_export_pdf`], which opens the platform save
//! dialog pre-filled with `<stem>.pdf` beside the document. A picked
//! path goes to [`SlateApp::run_pdf_export`]: the parsed blocks, the
//! persisted options, the resolved palette, and the path move to a
//! [`gpui::BackgroundExecutor`] task that builds the render engines
//! once, memoizes diagram resolution per `(kind, source)`, runs the
//! pure [`crate::pdf_export`] engine, and atomically writes the file.
//! The result lands back on the entity as the dark-pill success toast
//! (mockup `pdf-export-option-c.html`) or the persistent error toast.
//!
//! Everything heavy runs off the UI thread; the dialog itself follows
//! the `prompt_export_theme` precedent in theme_menu.rs.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use gpui::Context;

use super::{SlateApp, active_variant};
use crate::diagram_theme::DiagramTheme;
use crate::markdown::Block;
use crate::markdown_render::Palette;
use crate::pdf_export::{
    DiagramKind, DiagramOutcome, ExportRequest, PdfExport, PdfPalette, export_pdf, write_atomic,
};
use crate::pdf_options::{PdfOptions, PdfTheme};
use crate::surfaces::SurfaceKind;

impl SlateApp {
    /// Issue #135: the export seam behind the popover's `Save PDF…`
    /// button. The in-flight state rises while the save dialog waits —
    /// the button renders `Exporting…` behind it — and a cancelled
    /// dialog resets it without a toast (the user simply changed their
    /// mind). Missing document: no-op, mirroring the old seam's guard.
    pub(crate) fn prompt_export_pdf(&mut self, cx: &mut Context<Self>) {
        let Some(document) = &self.document else {
            return;
        };
        let directory = document
            .path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        let suggested = suggested_pdf_name(&document.file_name());
        self.pdf_exporting = true;
        cx.notify();
        let rx = cx.prompt_for_new_path(&directory, Some(suggested.as_str()));
        let entity = self.entity.clone();
        cx.spawn(async move |_entity, cx| {
            let picked = match rx.await {
                Ok(Ok(Some(path))) => Some(path),
                _ => None,
            };
            cx.update(|cx| {
                let _ = entity.update(cx, |this, cx| match picked {
                    Some(path) => this.run_pdf_export(path, cx),
                    None => this.cancel_pdf_export(cx),
                });
            });
        })
        .detach();
    }

    /// Issue #135: a cancelled save dialog — reset the in-flight state
    /// silently.
    pub(crate) fn cancel_pdf_export(&mut self, cx: &mut Context<Self>) {
        self.pdf_exporting = false;
        cx.notify();
    }

    /// Issue #135: run the export for a picked path. The document is
    /// parsed on the UI thread (cheap, and it must reflect the buffer
    /// as the user sees it); the render + serialize + write all run in
    /// the background task.
    pub(crate) fn run_pdf_export(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let Some(document) = &self.document else {
            self.pdf_exporting = false;
            cx.notify();
            return;
        };
        let title = document.file_name();
        let base_dir = document.path.parent().map(Path::to_path_buf);
        // The parser takes a `&str`; copy the buffer once (the same
        // pattern `preview_view` uses) rather than re-reading per call.
        let source_text = self.editor_state.read(cx).text().to_string();
        let blocks = crate::markdown::parse(&source_text);
        // Decision #5: the LightPrint option pins the built-in light
        // palette for the page and the diagrams alike; ActiveTheme
        // follows the live preview palette, and the diagram theme
        // derives from the same resolved palette the preview paints
        // with (issue #131's one-source-of-truth rule).
        let render_palette = crate::markdown_render::Palette::for_variant(active_variant(cx));
        let palette = match self.pdf_options.theme {
            PdfTheme::LightPrint => PdfPalette::light(),
            PdfTheme::ActiveTheme => PdfPalette::from_render_palette(&render_palette),
        };
        let theme = diagram_theme_for(self.pdf_options.theme, &render_palette);
        let options = self.pdf_options;
        // Issue #170: the remote-images setting at export time — the
        // same gate the preview engine applies (REQ-004).
        let remote_images = self.remote_images;
        self.pdf_exporting = true;
        cx.notify();

        // The async block holds no `.await`, so its future state is
        // exactly the (Send) arguments — the engines the sync worker
        // builds stay thread-local by construction.
        let reveal_path = path.clone();
        let task = cx.background_executor().spawn(async move {
            run_export_sync(
                blocks,
                options,
                title,
                palette,
                theme,
                path,
                base_dir,
                remote_images,
            )
        });
        let entity = self.entity.clone();
        cx.spawn(async move |_entity, cx| {
            let outcome = task.await;
            cx.update(|cx| {
                let _ = entity.update(cx, |this, cx| {
                    this.complete_pdf_export(reveal_path, outcome, cx)
                });
            });
        })
        .detach();
    }

    /// Issue #135: the worker's landing — reset the in-flight state
    /// and raise the mockup's toast: the dark success pill with the
    /// green `✓`, the `Exported <name> (<N> pages)` message, and the
    /// `Show in folder` reveal; or the persistent error pill.
    pub(crate) fn complete_pdf_export(
        &mut self,
        path: PathBuf,
        outcome: Result<PdfExport, String>,
        cx: &mut Context<Self>,
    ) {
        self.pdf_exporting = false;
        match outcome {
            Ok(export) => self.show_pdf_exported_toast(&path, export.pages, cx),
            Err(reason) => self.show_pdf_error_toast(&reason, cx),
        }
        cx.notify();
    }

    /// Issue #135: reveal `path` in the OS file manager — the toast's
    /// `Show in folder` action. A failed spawn is silent: the file
    /// exists either way, and the toast dismisses regardless.
    pub(crate) fn reveal_in_file_manager(&self, path: &Path) {
        #[cfg(target_os = "macos")]
        let mut command = {
            let mut command = std::process::Command::new("open");
            command.arg("-R").arg(path);
            command
        };
        #[cfg(target_os = "windows")]
        let mut command = {
            let mut command = std::process::Command::new("explorer");
            command.arg(format!("/select,{}", path.display()));
            command
        };
        #[cfg(all(unix, not(target_os = "macos")))]
        let mut command = {
            let mut command = std::process::Command::new("xdg-open");
            command.arg(path.parent().unwrap_or_else(|| Path::new(".")));
            command
        };
        let _ = command.spawn();
    }
}

/// Issue #135 (decision #5 + #131's one-source-of-truth rule): which
/// `DiagramTheme` renders the export's Mermaid/PlantUML/math PNGs.
/// `LightPrint` pins the built-in light palette — deriving the theme
/// from the live preview palette would paint dark-mode ink on the
/// white print page when the app runs in Dark mode. `ActiveTheme`
/// follows the live preview palette.
pub(crate) fn diagram_theme_for(theme: PdfTheme, render_palette: &Palette) -> DiagramTheme {
    match theme {
        PdfTheme::LightPrint => DiagramTheme::from_palette(&Palette::light()),
        PdfTheme::ActiveTheme => DiagramTheme::from_palette(render_palette),
    }
}

/// Issue #135: the `<stem>.pdf` suggestion for the save dialog. Pure
/// and unit-tested below; a name without an extension keeps its full
/// text as the stem.
pub(crate) fn suggested_pdf_name(file_name: &str) -> String {
    let stem = Path::new(file_name)
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .filter(|stem| !stem.is_empty())
        .unwrap_or_else(|| file_name.to_string());
    format!("{stem}.pdf")
}

/// The whole export off the UI thread: build the render engines once,
/// resolve every diagram through a `(kind, source)`-memoized callback
/// (Mermaid/math through the preview's own pure-Rust renderers,
/// PlantUML through the native themed pipeline), run the pure PDF
/// engine, and atomically write the file. Every failure surfaces as
/// the error toast's reason.
fn run_export_sync(
    blocks: Vec<Block>,
    options: PdfOptions,
    title: String,
    palette: PdfPalette,
    theme: DiagramTheme,
    path: PathBuf,
    base_dir: Option<PathBuf>,
    // Issue #170 (REQ-004): the `remote_images` setting at export
    // time — remote image sources fetch only while it is on, the
    // same gate the preview engine applies.
    remote_images: bool,
) -> Result<PdfExport, String> {
    let mut engines = crate::surfaces::build_engines();
    let mut memo: HashMap<(DiagramKind, String), Result<Vec<u8>, String>> = HashMap::new();
    let mut resolve = |kind: DiagramKind, source: &str| -> DiagramOutcome {
        let key = (kind, source.to_string());
        if let Some(hit) = memo.get(&key) {
            return match hit {
                Ok(bytes) => DiagramOutcome::Png(bytes.clone()),
                Err(reason) => DiagramOutcome::Failed(reason.clone()),
            };
        }
        let outcome = match kind {
            DiagramKind::PlantUml => crate::plantuml::render_native_themed(source, &theme)
                .map_or_else(|reason| DiagramOutcome::Failed(reason), DiagramOutcome::Png),
            DiagramKind::Mermaid | DiagramKind::MathInline | DiagramKind::MathDisplay => {
                let surface = match kind {
                    DiagramKind::Mermaid => SurfaceKind::Mermaid,
                    DiagramKind::MathInline => SurfaceKind::MathInline,
                    _ => SurfaceKind::MathDisplay,
                };
                crate::surfaces::render_surface(surface, source, &mut engines, &theme)
                    .map_or_else(|reason| DiagramOutcome::Failed(reason), DiagramOutcome::Png)
            }
        };
        memo.insert(
            key,
            match &outcome {
                DiagramOutcome::Png(bytes) => Ok(bytes.clone()),
                DiagramOutcome::Failed(reason) => Err(reason.clone()),
            },
        );
        outcome
    };
    let mut request = ExportRequest {
        blocks: &blocks,
        options: &options,
        title: &title,
        palette,
        resolve: &mut resolve,
        base_dir: base_dir.as_deref(),
        remote_images,
    };
    let export = export_pdf(&mut request).map_err(|e| e.to_string())?;
    write_atomic(&path, &export.bytes).map_err(|e| format!("write failed: {e}"))?;
    Ok(export)
}

#[cfg(test)]
mod tests {
    // Named imports only: a glob of this module would drag the gpui
    // `#[test]`-style harness items into the unit-test scope (the
    // headless-tests naming collision this repo already pins).
    use super::{diagram_theme_for, suggested_pdf_name};
    use crate::diagram_theme::DiagramTheme;
    use crate::markdown_render::Palette;
    use crate::pdf_options::PdfTheme;
    use crate::theme::VariantKind;

    /// Decision #5: `LightPrint` pins the light diagram theme even
    /// when the app runs in Dark mode (the dark render palette must
    /// not leak onto the white print page); `ActiveTheme` derives
    /// from the live preview palette.
    #[test]
    fn lightprint_pins_the_light_diagram_theme() {
        let dark = Palette::for_variant(VariantKind::Dark);
        assert_ne!(
            dark,
            Palette::light(),
            "fixture: dark must differ from light"
        );
        assert_eq!(
            diagram_theme_for(PdfTheme::LightPrint, &dark),
            DiagramTheme::from_palette(&Palette::light()),
            "LightPrint must ignore the dark render palette"
        );
        assert_eq!(
            diagram_theme_for(PdfTheme::ActiveTheme, &dark),
            DiagramTheme::from_palette(&dark),
            "ActiveTheme must follow the live preview palette"
        );
    }

    /// The dialog suggestion swaps the extension and nothing else.
    #[test]
    fn suggested_pdf_name_replaces_the_extension() {
        assert_eq!(suggested_pdf_name("notes.md"), "notes.pdf");
        assert_eq!(suggested_pdf_name("architecture.md"), "architecture.pdf");
        assert_eq!(suggested_pdf_name("a.b.md"), "a.b.pdf");
    }

    /// Extension-less and non-ASCII names keep their stem; an empty
    /// name degrades to the bare suffix instead of panicking.
    #[test]
    fn suggested_pdf_name_handles_edge_names() {
        assert_eq!(suggested_pdf_name("README"), "README.pdf");
        assert_eq!(suggested_pdf_name("한글.md"), "한글.pdf");
        assert_eq!(suggested_pdf_name("notes.pdf"), "notes.pdf");
        assert_eq!(suggested_pdf_name(""), ".pdf");
    }
}
