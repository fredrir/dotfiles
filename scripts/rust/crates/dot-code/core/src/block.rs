use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bracket {
    Round,
    Square,
    Curly,
}

#[derive(Default)]
pub struct Pairs {
    open: Vec<(Bracket, usize)>,
    regions: Vec<Range<usize>>,
}

impl Pairs {
    pub fn open(&mut self, bracket: Bracket, start: usize) {
        self.open.push((bracket, start));
    }

    pub fn close(&mut self, bracket: Bracket, end: usize) {
        let Some(index) = self.open.iter().rposition(|(open, _)| *open == bracket) else {
            return;
        };
        self.regions.push(self.open[index].1..end);
        self.open.truncate(index);
    }

    pub fn regions(self) -> Vec<Range<usize>> {
        self.regions
    }
}

pub fn brackets(source: &str, opaque: &[Range<usize>]) -> Vec<Range<usize>> {
    let mut opaque: Vec<&Range<usize>> = opaque.iter().collect();
    opaque.sort_by_key(|range| range.start);
    let mut opaque = opaque.into_iter().peekable();
    let mut pairs = Pairs::default();
    let mut resume = 0;
    for (offset, byte) in source.bytes().enumerate() {
        while let Some(range) = opaque.next_if(|range| range.start <= offset) {
            resume = resume.max(range.end);
        }
        if offset < resume {
            continue;
        }
        match byte {
            b'(' => pairs.open(Bracket::Round, offset),
            b'[' => pairs.open(Bracket::Square, offset),
            b'{' => pairs.open(Bracket::Curly, offset),
            b')' => pairs.close(Bracket::Round, offset + 1),
            b']' => pairs.close(Bracket::Square, offset + 1),
            b'}' => pairs.close(Bracket::Curly, offset + 1),
            _ => {}
        }
    }
    pairs.regions()
}

pub fn enclosing(regions: &[Range<usize>], selection: &Range<usize>) -> Vec<Range<usize>> {
    let mut enclosing: Vec<Range<usize>> = regions
        .iter()
        .filter(|region| encloses(region, selection))
        .cloned()
        .collect();
    enclosing.sort_by_key(|region| region.len());
    enclosing
}

fn encloses(region: &Range<usize>, selection: &Range<usize>) -> bool {
    if selection.is_empty() {
        region.start < selection.start && selection.end <= region.end
    } else {
        region.start <= selection.start && selection.end <= region.end
    }
}
