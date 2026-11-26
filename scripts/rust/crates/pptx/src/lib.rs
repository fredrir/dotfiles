#![forbid(unsafe_code)]

mod slide;

use pptx_edit::DeckSession;
use pptx_render::SlideRenderer;
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub struct Deck {
    session: DeckSession,
    renderer: SlideRenderer,
}

/// A self-contained image plus the text equivalent for the webview's image element.
#[wasm_bindgen(getter_with_clone)]
pub struct Preview {
    pub description: String,
    pub svg: String,
}

#[wasm_bindgen]
impl Deck {
    #[wasm_bindgen(constructor)]
    pub fn open(bytes: &[u8]) -> Result<Deck, String> {
        let session = DeckSession::open(bytes, 1)
            .map_err(|error| format!("Could not open the presentation. {error}"))?;
        Ok(Self {
            session,
            renderer: SlideRenderer::new(),
        })
    }

    #[wasm_bindgen(getter)]
    pub fn count(&self) -> usize {
        self.session.package().slides.len()
    }

    pub fn render(&self, index: usize) -> Result<Preview, String> {
        if index >= self.count() {
            return Err("Slide index is out of range.".into());
        }
        let scope = self.session.slide_scope(index).map_err(|e| e.to_string())?;
        let package = self.session.package();
        let slide = self
            .renderer
            .layout_scoped_slide(package, &scope)
            .map_err(|e| e.to_string())?;
        Ok(slide::preview(&slide.display_list, &package.media))
    }
}

/// Source paragraph and its UTF-16 offset in the PowerPoint text story.
#[wasm_bindgen]
pub struct Paragraph {
    #[wasm_bindgen(getter_with_clone)]
    pub text: String,
    pub start: u32,
}

#[wasm_bindgen]
impl Deck {
    pub fn paragraph(&self, story: &str, offset: u32) -> Result<Paragraph, String> {
        let snapshot = self.session.story(story).map_err(|e| e.to_string())?;
        let mut start = 0;
        for paragraph in snapshot.paragraphs {
            let text: String = paragraph.runs.into_iter().map(|run| run.text).collect();
            let end = start + text.encode_utf16().count() as u32;
            if offset <= end {
                return Ok(Paragraph { start, text });
            }
            start = end + 1;
        }
        Err("The selected paragraph no longer exists.".into())
    }

    pub fn replace_paragraph(
        &self,
        index: usize,
        shape: &str,
        story: &str,
        offset: u32,
        before: &str,
        after: &str,
    ) -> Result<Vec<u8>, String> {
        use pptx_edit::{EditRequest, EditStep, TextGuard, TextRange, TextTarget};
        let paragraph = self.paragraph(story, offset)?;
        if paragraph.text != before || paragraph.start != offset {
            return Err("The paragraph changed. Select it again.".into());
        }
        // Keep the original runs and formatting on both sides of the edit.
        let prefix: usize = before
            .chars()
            .zip(after.chars())
            .take_while(|(a, b)| a == b)
            .map(|(ch, _)| ch.len_utf8())
            .sum();
        let (old, new) = (&before[prefix..], &after[prefix..]);
        let suffix: usize = old
            .chars()
            .rev()
            .zip(new.chars().rev())
            .take_while(|(a, b)| a == b)
            .map(|(ch, _)| ch.len_utf8())
            .sum();
        let old = &old[..old.len() - suffix];
        let new = &new[..new.len() - suffix];
        let start = offset + before[..prefix].encode_utf16().count() as u32;
        let scope = self.session.slide_scope(index).map_err(|e| e.to_string())?;
        let target = TextTarget::Range(TextRange {
            slide_id: scope.slide.id,
            shape_id: shape.to_owned(),
            story_id: story.to_owned(),
            start,
            end: start + old.encode_utf16().count() as u32,
        });
        let request = EditRequest {
            expect_version: self.session.version(),
            source: Default::default(),
            history: Default::default(),
            steps: vec![EditStep::ReplaceText {
                target,
                text: new.to_owned(),
                expect: Some(TextGuard {
                    text: old.to_owned(),
                }),
            }],
        };
        self.session
            .apply_edits(&request)
            .map_err(|e| e.to_string())?
            .map_err(|refusal| refusal.failure.message)?;
        self.renderer.save(&self.session).map_err(|e| e.to_string())
    }
}
