#![forbid(unsafe_code)]

use pptx::Deck;

// This deck has a title layout, a table, a native shape and an embedded PNG.
// Its presentation order is slide2.xml followed by slide1.xml.
const DECK: &[u8] = include_bytes!("fixtures/slides.pptx");

#[test]
fn renders_in_presentation_order_with_text_geometry_and_embedded_media() {
    let deck = Deck::open(DECK).unwrap();
    assert_eq!(deck.count(), 2);
    let first = deck.render(0).unwrap();
    assert!(first.description.contains("Second slide"));
    assert!(first.description.contains("Quarter\nTotal\nQ1\n120"));
    assert!(first.svg.contains("data:image/png;base64,"));
    assert!(first.svg.contains(r##"fill="#1955A3""##));
    let title = deck.render(1).unwrap();
    assert!(title.svg.contains(">First &amp; &lt;opening&gt;</tspan>"));
    assert!(
        title
            .description
            .contains("Subtitle from a layout placeholder")
    );
    assert_eq!(first.svg, deck.render(0).unwrap().svg);
}

#[test]
fn rejects_invalid_documents_and_out_of_range_slides() {
    assert!(Deck::open(b"this is not a presentation").is_err());
    let deck = Deck::open(DECK).unwrap();
    assert!(deck.render(deck.count()).is_err());
}

#[test]
fn edit_round_trips_unicode_and_leaves_other_slides_intact() {
    let deck = Deck::open(DECK).unwrap();
    let first = deck.render(0).unwrap();
    let shape = "slide:1:256:shape:0";
    let story = "story:slide:1:256:shape:0:0";
    let text = deck.paragraph(story, 3).unwrap();
    assert_eq!(text.text, "First & <opening>");
    assert!(
        deck.replace_paragraph(1, shape, story, 0, "stale", "new")
            .is_err()
    );
    let bytes = deck
        .replace_paragraph(
            1,
            shape,
            story,
            text.start,
            &text.text,
            "First 🦊 <opening>",
        )
        .unwrap();
    let reopened = Deck::open(&bytes).unwrap();
    assert_eq!(reopened.render(0).unwrap().svg, first.svg);
    assert_eq!(
        reopened.paragraph(story, 6).unwrap().text,
        "First 🦊 <opening>"
    );
    let bytes = reopened
        .replace_paragraph(1, shape, story, 0, "First 🦊 <opening>", "First 🦊 <final>")
        .unwrap();
    assert!(
        Deck::open(&bytes)
            .unwrap()
            .render(1)
            .unwrap()
            .description
            .contains("First 🦊 <final>")
    );
}
