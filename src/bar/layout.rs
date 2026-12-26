//! Bar layout and hit testing. Pure logic, in logical pixels.
//!
//! Left: logo, app name, then app menu titles. Center: room for the pill. Right (left to right): input
//! language, volume, battery, Wi-Fi, search, Control Center, clock. Left and right content never enters the
//! center room: the app name is truncated, menu titles that do not fit are hidden from the end,
//! right items that do not fit are hidden from the leftmost one.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Item {
    Brand,
    App,
    /// The n-th app menu title.
    Title(u8),
    Lyrics,
    StatCpu,
    StatMem,
    StatDisk,
    StatNet,
    TrayOverflow,
    Focus,
    Input,
    Bluetooth,
    Volume,
    Battery,
    Wifi,
    Search,
    Control,
    Privacy,
    Weather,
    Clock,
}

/// Default order of the status items that can be moved with Ctrl+drag.
pub const DEFAULT_ORDER: [Item; 7] = [
    // The AI icon sits just right of the Background Apps (TrayOverflow) icon; a saved order.txt still wins.
    Item::Search,
    Item::Focus,
    Item::Input,
    Item::Bluetooth,
    Item::Volume,
    Item::Battery,
    Item::Wifi,
];

pub fn is_movable(item: Item) -> bool {
    DEFAULT_ORDER.contains(&item)
}

pub fn item_key(item: Item) -> Option<&'static str> {
    match item {
        Item::Focus => Some("focus"),
        Item::Input => Some("input"),
        Item::Bluetooth => Some("bluetooth"),
        Item::Volume => Some("volume"),
        Item::Battery => Some("battery"),
        Item::Wifi => Some("wifi"),
        Item::Search => Some("search"),
        _ => None,
    }
}

pub fn item_from_key(key: &str) -> Option<Item> {
    match key.trim().to_ascii_lowercase().as_str() {
        "focus" => Some(Item::Focus),
        "input" => Some(Item::Input),
        "bluetooth" => Some(Item::Bluetooth),
        "volume" | "sound" => Some(Item::Volume),
        "battery" => Some(Item::Battery),
        "wifi" => Some(Item::Wifi),
        "search" | "spotlight" => Some(Item::Search),
        _ => None,
    }
}

/// Builds the full order of movable items from the config's name list (duplicates dropped,
/// items not mentioned still go at the end in default order).
pub fn resolve_order(names: &[String]) -> Vec<Item> {
    let mut out = Vec::with_capacity(DEFAULT_ORDER.len());
    for name in names {
        if let Some(item) = item_from_key(name) {
            if !out.contains(&item) {
                out.push(item);
            }
        }
    }
    for item in DEFAULT_ORDER {
        if !out.contains(&item) {
            out.push(item);
        }
    }
    out
}

/// Moves `item` to the position of `target` in `order`; true if the order changed.
pub fn reorder_move(order: &mut Vec<Item>, item: Item, target: Item) -> bool {
    if item == target {
        return false;
    }
    let (Some(from), Some(to)) = (
        order.iter().position(|&i| i == item),
        order.iter().position(|&i| i == target),
    ) else {
        return false;
    };
    let moved = order.remove(from);
    order.insert(to, moved);
    true
}

pub const BRAND_W: f32 = 41.0;
/// Left/right padding of the app name and menu titles.
pub const APP_PAD: f32 = 11.0;
/// Highlights for the logo, app name, and menu titles extend this far left and right.
pub const HIGHLIGHT_EXTRA: f32 = 5.0;
/// Left/right padding of the clock.
pub const CLOCK_PAD: f32 = 8.0;
/// Left/right padding of the other status items.
pub const STATUS_PAD: f32 = 10.0;
/// Left/right padding of the privacy dot (small, between Control Center and the clock).
pub const PRIVACY_PAD: f32 = 5.0;
/// Left/right padding of the stat cells (4 pt total gap between cells).
pub const STAT_PAD: f32 = 2.0;
/// Minimum distance from the pill room.
pub const CENTER_GAP: f32 = 8.0;
/// An app name narrower than this is not shown at all.
const APP_MIN_TEXT: f32 = 24.0;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Slot {
    pub item: Item,
    pub left: f32,
    pub right: f32,
}

impl Slot {
    #[cfg(test)]
    pub fn width(&self) -> f32 {
        self.right - self.left
    }

    /// Content width (without padding).
    pub fn inner(&self) -> (f32, f32) {
        let pad = match self.item {
            Item::Brand => 0.0,
            Item::App | Item::Title(_) => APP_PAD,
            Item::Clock => CLOCK_PAD,
            Item::Privacy => PRIVACY_PAD,
            Item::StatCpu | Item::StatMem | Item::StatDisk | Item::StatNet => STAT_PAD,
            _ => STATUS_PAD,
        };
        (self.left + pad, self.right - pad)
    }
}

pub struct Request<'a> {
    pub width: f32,
    /// Width of the idle/music pill; 0 when the pill is off.
    pub center: f32,
    pub inset_left: f32,
    pub inset_right: f32,
    pub brand: bool,
    /// App name text width (None = hidden).
    pub app: Option<f32>,
    /// App menu title text widths.
    pub titles: &'a [f32],
    /// Right items from left to right with their content widths.
    pub right: &'a [(Item, f32)],
}

pub fn arrange(r: &Request) -> Vec<Slot> {
    let mut slots = Vec::new();
    let half = if r.center > 0.0 {
        r.center / 2.0 + CENTER_GAP
    } else {
        0.0
    };
    let (center_left, center_right) = (r.width / 2.0 - half, r.width / 2.0 + half);

    let mut x = r.inset_left;
    if r.brand && x + BRAND_W <= center_left {
        slots.push(Slot {
            item: Item::Brand,
            left: x,
            right: x + BRAND_W,
        });
        x += BRAND_W;
    }
    if let Some(full) = r.app {
        let text = full.min(center_left - x - 2.0 * APP_PAD);
        if text > 0.0 && text >= full.min(APP_MIN_TEXT) {
            slots.push(Slot {
                item: Item::App,
                left: x,
                right: x + text + 2.0 * APP_PAD,
            });
            x += text + 2.0 * APP_PAD;
        }
    }
    // Menu titles are never truncated: those that do not fit are hidden from the end.
    let widths: Vec<f32> = r.titles.iter().map(|w| w + 2.0 * APP_PAD).collect();
    let shown = super::appmenu::fit(&widths, x, center_left);
    for (i, w) in widths
        .into_iter()
        .take(shown.min(u8::MAX as usize))
        .enumerate()
    {
        slots.push(Slot {
            item: Item::Title(i as u8),
            left: x,
            right: x + w,
        });
        x += w;
    }

    let mut x = r.width - r.inset_right;
    let mut right = Vec::new();
    for &(item, inner) in r.right.iter().rev() {
        let pad = match item {
            Item::Clock => CLOCK_PAD,
            Item::Privacy => PRIVACY_PAD,
            Item::StatCpu | Item::StatMem | Item::StatDisk | Item::StatNet => STAT_PAD,
            _ => STATUS_PAD,
        };
        let left = x - inner - 2.0 * pad;
        if left < center_right {
            break;
        }
        right.push(Slot {
            item,
            left,
            right: x,
        });
        x = left;
    }
    right.reverse();
    slots.extend(right);
    slots
}

pub fn hit(slots: &[Slot], x: f32) -> Option<Item> {
    slots
        .iter()
        .find(|s| x >= s.left && x < s.right)
        .map(|s| s.item)
}

/// Highlight area: bar height; logo, app name, and menu titles extend 5 px left and right.
pub fn highlight(slot: &Slot) -> (f32, f32) {
    let extra = match slot.item {
        Item::Brand | Item::App | Item::Title(_) => HIGHLIGHT_EXTRA,
        _ => 0.0,
    };
    (slot.left - extra, slot.right + extra)
}

/// Items that can be switched by hovering while a menu is open (logo, app name, menu titles).
pub fn switchable(item: Item) -> bool {
    matches!(item, Item::Brand | Item::App | Item::Title(_))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn right() -> Vec<(Item, f32)> {
        vec![
            (Item::Input, 15.0),
            (Item::Volume, 15.0),
            (Item::Battery, 24.5),
            (Item::Wifi, 16.0),
            (Item::Search, 14.0),
            (Item::Control, 16.0),
            (Item::Clock, 100.0),
        ]
    }

    fn request(width: f32, app: f32, items: &[(Item, f32)]) -> Request<'_> {
        Request {
            width,
            center: 150.0,
            inset_left: 6.0,
            inset_right: 10.0,
            brand: true,
            app: Some(app),
            titles: &[],
            right: items,
        }
    }

    #[test]
    fn wide_screen_places_everything() {
        let items = right();
        let slots = arrange(&request(1920.0, 80.0, &items));
        assert_eq!(slots.len(), 9);
        assert_eq!(
            slots[0],
            Slot {
                item: Item::Brand,
                left: 6.0,
                right: 47.0
            }
        );
        assert_eq!(
            slots[1],
            Slot {
                item: Item::App,
                left: 47.0,
                right: 149.0
            }
        );
        let clock = slots.last().unwrap();
        assert_eq!(
            (clock.item, clock.right, clock.width()),
            (Item::Clock, 1910.0, 116.0)
        );
        let control = slots[slots.len() - 2];
        assert_eq!(
            (control.item, control.right, control.width()),
            (Item::Control, 1794.0, 36.0)
        );
        // Consecutive with no gaps.
        for pair in slots[2..].windows(2) {
            assert_eq!(pair[0].right, pair[1].left);
        }
    }

    #[test]
    fn long_app_name_stops_before_the_pill() {
        let items = right();
        let r = request(1000.0, 5000.0, &items);
        let slots = arrange(&r);
        let app = slots.iter().find(|s| s.item == Item::App).unwrap();
        assert_eq!(app.right, 500.0 - 75.0 - CENTER_GAP);
    }

    #[test]
    fn narrow_screen_drops_leftmost_right_items() {
        let items = right();
        let slots = arrange(&request(640.0, 50.0, &items));
        let kinds: Vec<Item> = slots.iter().map(|s| s.item).collect();
        assert!(kinds.contains(&Item::Clock));
        assert!(!kinds.contains(&Item::Input));
        let first_right = slots
            .iter()
            .find(|s| s.item != Item::Brand && s.item != Item::App);
        assert!(first_right.unwrap().left >= 320.0 + 75.0 + CENTER_GAP);
    }

    #[test]
    fn hit_and_highlight() {
        let items = right();
        let slots = arrange(&request(1920.0, 80.0, &items));
        assert_eq!(hit(&slots, 10.0), Some(Item::Brand));
        assert_eq!(hit(&slots, 100.0), Some(Item::App));
        assert_eq!(hit(&slots, 960.0), None);
        assert_eq!(hit(&slots, 1900.0), Some(Item::Clock));
        assert_eq!(hit(&slots, 1915.0), None);
        assert_eq!(highlight(&slots[1]), (42.0, 154.0));
        assert_eq!(highlight(&slots[0]), (1.0, 52.0));
        assert!(switchable(Item::Title(3)) && !switchable(Item::Clock));
    }

    #[test]
    fn titles_follow_the_app_name_and_hide_from_the_end() {
        let items = right();
        let titles = [20.0, 20.0, 30.0, 40.0];
        let mut r = request(1920.0, 80.0, &items);
        r.titles = &titles;
        let slots = arrange(&r);
        let t: Vec<Slot> = slots
            .iter()
            .filter(|s| matches!(s.item, Item::Title(_)))
            .copied()
            .collect();
        assert_eq!(t.len(), 4);
        assert_eq!(
            (t[0].item, t[0].left, t[0].right),
            (Item::Title(0), 149.0, 191.0)
        );
        assert_eq!(
            (t[3].left, t[3].right),
            (191.0 + 42.0 + 52.0, 191.0 + 42.0 + 52.0 + 62.0)
        );
        assert_eq!(hit(&slots, 150.0), Some(Item::Title(0)));
        // Narrow screen: the last title goes first, nothing enters the pill room.
        let mut r = request(700.0, 80.0, &items);
        r.titles = &titles;
        let slots = arrange(&r);
        let center_left = 350.0 - 75.0 - CENTER_GAP;
        let shown: Vec<&Slot> = slots
            .iter()
            .filter(|s| matches!(s.item, Item::Title(_)))
            .collect();
        assert_eq!(shown.len(), 2);
        assert!(shown.iter().all(|s| s.right <= center_left));
        assert_eq!(shown[1].item, Item::Title(1));
    }

    #[test]
    fn without_pill_center_is_free() {
        let items = [(Item::Clock, 100.0)];
        let mut r = request(400.0, 1000.0, &items);
        r.center = 0.0;
        let slots = arrange(&r);
        let app = slots.iter().find(|s| s.item == Item::App).unwrap();
        assert_eq!(app.right, 200.0);
    }

    #[test]
    fn order_resolution_and_reorder() {
        let empty = resolve_order(&[]);
        assert_eq!(empty, DEFAULT_ORDER);
        let custom = resolve_order(&[
            "wifi".into(),
            "volume".into(),
            "wifi".into(),
            "bogus".into(),
        ]);
        assert_eq!(
            custom,
            vec![
                Item::Wifi,
                Item::Volume,
                Item::Search,
                Item::Focus,
                Item::Input,
                Item::Bluetooth,
                Item::Battery
            ]
        );
        let mut o = empty;
        assert!(reorder_move(&mut o, Item::Search, Item::Volume));
        assert_eq!(
            o,
            vec![
                Item::Focus,
                Item::Input,
                Item::Bluetooth,
                Item::Volume,
                Item::Search,
                Item::Battery,
                Item::Wifi
            ]
        );
        assert!(!reorder_move(&mut o, Item::Volume, Item::Volume));
    }
}
