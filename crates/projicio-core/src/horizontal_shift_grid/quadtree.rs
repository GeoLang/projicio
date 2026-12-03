// adapted from PROJ src/quadtree.hpp (MIT), see LICENSES/PROJ-MIT.txt

const BUCKET_CAPACITY: usize = 8;
// quadtree.hpp DEFAULT_SPLIT_RATIO, each half of a split covers 55% of its parent
const SPLIT_RATIO: f64 = 0.55;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Rectangle {
    pub(super) min_x: f64,
    pub(super) min_y: f64,
    pub(super) max_x: f64,
    pub(super) max_y: f64,
}

impl Rectangle {
    fn is_contained_by(&self, other: &Rectangle) -> bool {
        self.min_x >= other.min_x
            && self.max_x <= other.max_x
            && self.min_y >= other.min_y
            && self.max_y <= other.max_y
    }

    fn contains(&self, x: f64, y: f64) -> bool {
        (self.min_x..=self.max_x).contains(&x) && (self.min_y..=self.max_y).contains(&y)
    }

    fn intersects(&self, other: &Rectangle) -> bool {
        self.max_x >= other.min_x
            && self.min_x <= other.max_x
            && self.max_y >= other.min_y
            && self.min_y <= other.max_y
    }

    fn halves(&self) -> [Rectangle; 2] {
        // quadtree.hpp splitBounds cuts along x when the rectangle is wider than it is tall
        let (mut first, mut second) = (*self, *self);
        if self.max_x - self.min_x > self.max_y - self.min_y {
            let range = self.max_x - self.min_x;
            first.max_x = self.min_x + range * SPLIT_RATIO;
            second.min_x = self.max_x - range * SPLIT_RATIO;
        } else {
            let range = self.max_y - self.min_y;
            first.max_y = self.min_y + range * SPLIT_RATIO;
            second.min_y = self.max_y - range * SPLIT_RATIO;
        }
        [first, second]
    }
}

struct Node {
    rectangle: Rectangle,
    features: Vec<(usize, Rectangle)>,
    subnodes: Vec<Node>,
}

impl Node {
    fn new(rectangle: Rectangle) -> Self {
        Self {
            rectangle,
            features: Vec::new(),
            subnodes: Vec::new(),
        }
    }

    fn insert(&mut self, feature: usize, bounds: Rectangle) {
        if self.subnodes.is_empty() {
            if self.features.len() >= BUCKET_CAPACITY {
                let [first_half, second_half] = self.rectangle.halves();
                let [quarter_1, quarter_2] = first_half.halves();
                let [quarter_3, quarter_4] = second_half.halves();
                let quarters = [quarter_1, quarter_2, quarter_3, quarter_4];
                let splits = quarters.iter().all(|quarter| *quarter != self.rectangle)
                    && quarters
                        .iter()
                        .any(|quarter| bounds.is_contained_by(quarter));
                if splits {
                    self.subnodes = quarters.into_iter().map(Node::new).collect();
                    for (moved, moved_bounds) in std::mem::take(&mut self.features) {
                        self.insert(moved, moved_bounds);
                    }
                    self.insert(feature, bounds);
                    return;
                }
            }
        } else if let Some(subnode) = self
            .subnodes
            .iter_mut()
            .find(|subnode| bounds.is_contained_by(&subnode.rectangle))
        {
            subnode.insert(feature, bounds);
            return;
        }
        self.features.push((feature, bounds));
    }

    fn find_map<R>(&self, x: f64, y: f64, found: &mut impl FnMut(usize) -> Option<R>) -> Option<R> {
        if !self.rectangle.contains(x, y) {
            return None;
        }
        for (feature, bounds) in &self.features {
            if bounds.contains(x, y) {
                if let Some(result) = found(*feature) {
                    return Some(result);
                }
            }
        }
        for subnode in &self.subnodes {
            if let Some(result) = subnode.find_map(x, y, found) {
                return Some(result);
            }
        }
        None
    }

    fn collect_intersecting(&self, window: &Rectangle, found: &mut Vec<usize>) {
        if !self.rectangle.intersects(window) {
            return;
        }
        for (feature, bounds) in &self.features {
            if bounds.intersects(window) {
                found.push(*feature);
            }
        }
        for subnode in &self.subnodes {
            subnode.collect_intersecting(window, found);
        }
    }
}

pub(super) struct QuadTree {
    root: Node,
}

impl QuadTree {
    pub(super) fn new(bounds: Rectangle) -> Self {
        Self {
            root: Node::new(bounds),
        }
    }

    pub(super) fn insert(&mut self, feature: usize, bounds: Rectangle) {
        self.root.insert(feature, bounds);
    }

    pub(super) fn find_map<R>(
        &self,
        x: f64,
        y: f64,
        mut found: impl FnMut(usize) -> Option<R>,
    ) -> Option<R> {
        // quadtree.hpp search lists the features of a node before those of its subnodes, and tinshift takes the first match
        self.root.find_map(x, y, &mut found)
    }

    pub(super) fn features_intersecting(&self, window: &Rectangle) -> Vec<usize> {
        let mut found = Vec::new();
        self.root.collect_intersecting(window, &mut found);
        found
    }
}
