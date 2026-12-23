// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! Cache reuse, bounded lifetime, and invalidation by revision, width and
//! animation.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use super::*;

#[derive(Debug, Default)]
struct Cell {
    renders: AtomicUsize,
    tick: AtomicUsize,
    revision: AtomicU64,
}

impl HistoryCell for Cell {
    fn display_lines(&self, _width: u16) -> Vec<Line<'static>> {
        self.renders.fetch_add(1, Ordering::Relaxed);
        vec![format!("tick {}", self.tick.load(Ordering::Relaxed)).into()]
    }

    fn raw_lines(&self) -> Vec<Line<'static>> {
        Vec::new()
    }

    fn revision(&self) -> u64 {
        self.revision.load(Ordering::Relaxed)
    }

    fn transcript_animation_tick(&self) -> Option<u64> {
        Some(self.tick.load(Ordering::Relaxed) as u64)
    }
}

const PLAIN: CellPresentation = CellPresentation {
    separated: false,
    expanded: false,
    disclosure: false,
    detailed: false,
    retained: false,
};

fn get(cache: &mut LayoutCache, cell: &Arc<dyn HistoryCell>, width: u16) -> Arc<TextLayout> {
    cache.get(cell, width, PLAIN, || {
        TextLayout::new(cell.transcript_lines(width), width)
    })
}

#[test]
fn layouts_refresh_for_width_revision_and_animation() {
    let cell = Arc::new(Cell::default());
    let history = cell.clone() as Arc<dyn HistoryCell>;
    let renders = || cell.renders.load(Ordering::Relaxed);
    let mut cache = LayoutCache::default();
    cache.begin_frame();
    get(&mut cache, &history, 20);
    get(&mut cache, &history, 20);
    cache.begin_frame();
    get(&mut cache, &history, 20);
    assert_eq!(renders(), 1);
    // A change in place is laid out at once, within the frame.
    cell.revision.store(1, Ordering::Relaxed);
    get(&mut cache, &history, 20);
    assert_eq!(renders(), 2);
    // A tick at most once a frame, so measuring and painting agree.
    cell.tick.store(2, Ordering::Relaxed);
    get(&mut cache, &history, 20);
    assert_eq!(renders(), 2);
    cache.begin_frame();
    assert_eq!(get(&mut cache, &history, 20).text(), "tick 2");
    get(&mut cache, &history, 10);
    assert_eq!(renders(), 4);
}

#[test]
fn recent_entries_are_reused_and_old_entries_are_evicted() {
    let cells: Vec<_> = (0..100).map(|_| Arc::new(Cell::default())).collect();
    let mut cache = LayoutCache::default();
    cache.begin_frame();
    for cell in &cells {
        get(&mut cache, &(cell.clone() as Arc<dyn HistoryCell>), 20);
    }
    for index in [99, 98, 0] {
        get(
            &mut cache,
            &(cells[index].clone() as Arc<dyn HistoryCell>),
            20,
        );
    }
    assert_eq!(
        [99, 98, 0].map(|index| cells[index].renders.load(Ordering::Relaxed)),
        [1, 1, 2]
    );
}

#[test]
fn structured_cache_evicts_least_recently_used_and_tracks_bytes() {
    let key = |cell: &Arc<Cell>| Arc::as_ptr(cell).cast::<()>() as usize;
    let cells: Vec<_> = (0..80).map(|_| Arc::new(Cell::default())).collect();
    let mut cache = LayoutCache::default();
    cache.begin_frame();
    for cell in &cells {
        get(&mut cache, &(cell.clone() as Arc<dyn HistoryCell>), 20);
    }
    assert_eq!(cache.entries.len(), MAX_CACHED_ENTRIES);
    assert!(!cache.entries.contains_key(&key(&cells[0])));
    assert!(cache.entries.contains_key(&key(&cells[79])));
    let bytes: usize = cache
        .entries
        .values()
        .map(|entry| entry.layout.text().len())
        .sum();
    assert_eq!(cache.bytes, bytes);

    // The oldest entry still kept is used again and survives the next insert,
    // which evicts the entry after it instead.
    let oldest = cells[16].clone() as Arc<dyn HistoryCell>;
    get(&mut cache, &oldest, 20);
    assert_eq!(cells[16].renders.load(Ordering::Relaxed), 1);
    let fresh = Arc::new(Cell::default());
    get(&mut cache, &(fresh.clone() as Arc<dyn HistoryCell>), 20);
    assert_eq!(cache.entries.len(), MAX_CACHED_ENTRIES);
    assert!(cache.entries.contains_key(&key(&cells[16])));
    assert!(!cache.entries.contains_key(&key(&cells[17])));
    assert!(cache.entries.contains_key(&key(&fresh)));
    let bytes: usize = cache
        .entries
        .values()
        .map(|entry| entry.layout.text().len())
        .sum();
    assert_eq!(cache.bytes, bytes);
}

#[test]
fn replacing_one_cells_layout_keeps_its_bytes_and_reuses_the_slot() {
    let cell = Arc::new(Cell::default());
    let history = cell.clone() as Arc<dyn HistoryCell>;
    let mut cache = LayoutCache::default();
    cache.begin_frame();
    get(&mut cache, &history, 20);
    get(&mut cache, &history, 10);
    assert_eq!(cache.entries.len(), 1);
    let entry = cache.entries.values().next().expect("an entry");
    assert_eq!(cache.bytes, entry.layout.text().len());
    assert_eq!(entry.width, 10);
    assert_eq!(cell.renders.load(Ordering::Relaxed), 2);
}

#[derive(Debug)]
struct LongCell {
    lines: usize,
    renders: AtomicUsize,
}

impl HistoryCell for LongCell {
    fn display_lines(&self, _width: u16) -> Vec<Line<'static>> {
        self.renders.fetch_add(1, Ordering::Relaxed);
        (0..self.lines)
            .map(|_| Line::from("x".repeat(u16::MAX as usize)))
            .collect()
    }

    fn raw_lines(&self) -> Vec<Line<'static>> {
        Vec::new()
    }
}

#[test]
fn one_oversized_entry_stays_cached_until_another_entry_can_replace_it() {
    let big = Arc::new(LongCell {
        lines: 130,
        renders: AtomicUsize::new(0),
    });
    let history = big.clone() as Arc<dyn HistoryCell>;
    let mut cache = LayoutCache::default();
    cache.begin_frame();
    let width = u16::MAX;
    get(&mut cache, &history, width);
    assert_eq!(cache.entries.len(), 1);
    assert!(cache.bytes > MAX_CACHED_LAYOUT_BYTES);
    get(&mut cache, &history, width);
    assert_eq!(big.renders.load(Ordering::Relaxed), 1);
    assert_eq!(
        cache.entries.values().next().unwrap().layout.text().len(),
        cache.bytes
    );

    let small = Arc::new(Cell::default());
    get(&mut cache, &(small.clone() as Arc<dyn HistoryCell>), 20);
    assert_eq!(cache.entries.len(), 1);
    assert!(cache.bytes <= MAX_CACHED_LAYOUT_BYTES);
    assert_eq!(
        cache.bytes,
        cache.entries.values().next().unwrap().layout.text().len()
    );
    get(&mut cache, &history, width);
    assert_eq!(big.renders.load(Ordering::Relaxed), 2);
}

#[test]
fn layouts_refresh_on_theme_and_presentation_changes() {
    let previous = crate::render::highlight::current_syntax_theme();
    let cell = Arc::new(Cell::default());
    let history = cell.clone() as Arc<dyn HistoryCell>;
    let renders = || cell.renders.load(Ordering::Relaxed);
    let mut cache = LayoutCache::default();
    cache.begin_frame();
    get(&mut cache, &history, 20);
    cache.begin_frame();
    get(&mut cache, &history, 20);
    assert_eq!(renders(), 1);
    let expanded = CellPresentation {
        expanded: true,
        ..PLAIN
    };
    cache.get(&history, 20, expanded, || {
        TextLayout::new(history.transcript_lines(20), 20)
    });
    assert_eq!(renders(), 2);
    crate::render::highlight::set_syntax_theme(
        crate::render::highlight::resolve_theme_by_name("base16-ocean-dark", None).unwrap(),
    );
    get(&mut cache, &history, 20);
    assert_eq!(renders(), 3);
    crate::render::highlight::set_syntax_theme(previous);
}

#[test]
fn clearing_the_cache_resets_its_bytes_and_generation() {
    let cell = Arc::new(Cell::default());
    let history = cell.clone() as Arc<dyn HistoryCell>;
    let mut cache = LayoutCache::default();
    cache.begin_frame();
    get(&mut cache, &history, 20);
    let generation = cache.generation();
    cache.clear();
    assert!(cache.entries.is_empty());
    assert_eq!(cache.bytes, 0);
    assert_eq!(cache.generation(), generation.wrapping_add(1));
    cache.begin_frame();
    get(&mut cache, &history, 20);
    assert_eq!(cell.renders.load(Ordering::Relaxed), 2);
}

#[test]
fn an_activity_control_names_what_its_details_add() {
    let lines = |disclosure| ActivityTranscriptLines {
        activity: vec![Line::from("• Called shell")],
        disclosure,
    };
    let label = |layout: TextLayout| {
        let area = Rect::new(0, 0, 30, 2);
        let mut buffer = Buffer::empty(area);
        layout.render(area, &mut buffer, 1);
        (0..30)
            .map(|x| buffer[(x, 0)].symbol())
            .collect::<String>()
            .trim()
            .to_owned()
    };
    assert_eq!(
        label(activity_layout(
            lines(Some(ActivityDisclosure::OutputLines(1))),
            30,
            false
        )),
        "+ 1 line"
    );
    assert_eq!(
        label(activity_layout(
            lines(Some(ActivityDisclosure::OutputLines(3))),
            30,
            true
        )),
        "− Show less"
    );
    assert_eq!(
        label(activity_layout(
            lines(Some(ActivityDisclosure::Generic)),
            30,
            false
        )),
        "+ Show details"
    );
    // Nothing to disclose, no control.
    assert_eq!(activity_layout(lines(None), 30, false).row_count(), 1);
}
