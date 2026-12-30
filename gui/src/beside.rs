// SPDX-License-Identifier: MIT OR Apache-2.0
//! Two widgets side by side, or the second below the first where there is no room. `GtkFlowBox` does it too, but it keeps the Tab key: from a row with one the
//! keyboard went no further.
use gtk::{glib, prelude::*, subclass::prelude::*, Orientation};

glib::wrapper! {
    pub struct Beside(ObjectSubclass<Layout>) @extends gtk::LayoutManager;
}

/// The least room for the first of two widgets that stand `apart`: with less, the second goes below.
const WORDS: i32 = 200;

/// `second` beside `first`, or below it.
pub fn beside(first: &impl IsA<gtk::Widget>, second: &impl IsA<gtk::Widget>) -> gtk::Box {
    with(first, second, glib::Object::new::<Beside>())
}

/// `second`, some buttons, at the far end, and the words of `first` in the rest of the line; or below it.
pub fn apart(first: &impl IsA<gtk::Widget>, second: &impl IsA<gtk::Widget>) -> gtk::Box {
    let layout = glib::Object::new::<Beside>();
    layout.imp().apart.set(true);
    let both = with(first, second, layout);
    both.set_hexpand(true);
    both
}

fn with(first: &impl IsA<gtk::Widget>, second: &impl IsA<gtk::Widget>, layout: Beside) -> gtk::Box {
    let both = gtk::Box::new(Orientation::Horizontal, 0);
    both.append(first);
    both.append(second);
    both.set_layout_manager(Some(layout));
    both
}

#[derive(Default)]
pub struct Layout {
    apart: std::cell::Cell<bool>,
}

impl Layout {
    /// The width of the first when both fit in `w`.
    fn first(&self, a: i32, b: i32, w: i32) -> Option<i32> {
        if self.apart.get() {
            (b == 0 || a.min(WORDS) + b <= w).then(|| w - b)
        } else {
            (a + b <= w).then_some(a)
        }
    }
}

fn children(of: &gtk::Widget) -> Option<[gtk::Widget; 2]> {
    Some([of.first_child()?, of.last_child()?])
}

/// The least and the natural size.
fn size(w: &gtk::Widget, o: Orientation, other: i32) -> (i32, i32) {
    let (min, nat, ..) = w.measure(o, other);
    (min, nat)
}

fn width(w: &gtk::Widget) -> i32 {
    size(w, Orientation::Horizontal, -1).1
}

fn height(w: &gtk::Widget, width: i32) -> i32 {
    size(w, Orientation::Vertical, width).1
}

#[glib::object_subclass]
impl ObjectSubclass for Layout {
    const NAME: &'static str = "PanpakBeside";
    type Type = Beside;
    type ParentType = gtk::LayoutManager;
}

impl ObjectImpl for Layout {}

impl LayoutManagerImpl for Layout {
    fn request_mode(&self, _: &gtk::Widget) -> gtk::SizeRequestMode {
        gtk::SizeRequestMode::HeightForWidth
    }

    fn measure(&self, widget: &gtk::Widget, o: Orientation, other: i32) -> (i32, i32, i32, i32) {
        let Some([a, b]) = children(widget) else {
            return (0, 0, -1, -1);
        };
        if o == Orientation::Horizontal {
            let ((min_a, a), (min_b, b)) = (size(&a, o, -1), size(&b, o, -1));
            return (min_a.max(min_b), a + b, -1, -1);
        }
        let (wa, wb) = (width(&a), width(&b));
        let all = if other < 0 {
            height(&a, wa).max(height(&b, wb))
        } else if let Some(wa) = self.first(wa, wb, other) {
            height(&a, wa).max(height(&b, wb))
        } else {
            height(&a, wa.min(other)) + height(&b, wb.min(other))
        };
        (all, all, -1, -1)
    }

    fn allocate(&self, widget: &gtk::Widget, w: i32, h: i32, _: i32) {
        let Some([a, b]) = children(widget) else {
            return;
        };
        let (wa, wb) = (width(&a), width(&b));
        let put = |c: &gtk::Widget, x: i32, y: i32, cw: i32, ch: i32| {
            let rtl = widget.direction() == gtk::TextDirection::Rtl;
            let x = if rtl { w - x - cw } else { x };
            c.size_allocate(&gtk::Allocation::new(x, y, cw, ch), -1);
        };
        if let Some(wa) = self.first(wa, wb, w) {
            let (ha, hb) = (height(&a, wa), height(&b, wb));
            put(&a, 0, (h - ha) / 2, wa, ha);
            put(&b, wa, (h - hb) / 2, wb, hb);
        } else {
            let (wa, wb) = (wa.min(w), wb.min(w));
            let ha = height(&a, wa);
            put(&a, 0, 0, wa, ha);
            put(&b, 0, ha, wb, height(&b, wb));
        }
    }
}
