//! Graph positions are in world points. Only the camera transforms them into
//! viewport points, so links and native button hit targets always agree.
use super::{Ground, Screen, Team, Worker, accent, agents, art, crew, small, strong};
use crate::{
    look,
    views::parts::{self, icons},
};
use rune::{Cursor, El, Phase, Shape, canvas, col, el, row, text};

const W: f32 = 156.;
const H: f32 = 58.;
const COLUMN: f32 = W + 22.;
const ROW: f32 = H + 16.;
/// So far ahead of its workers a shared connector goes down.
const TAP: f32 = 11.;
const LEVEL: f32 = H + 46.;
/// The controls below the graph, with what is free under them.
const BAR: f32 = 44.;
type Point = [f32; 2];

struct Node<'a> {
    worker: &'a Worker,
    center: Point,
    parent: Point,
    // A wide group of leaf siblings taps into a shared vertical connector.
    folded: bool,
}

struct Graph<'a> {
    nodes: Vec<Node<'a>>,
    root: Point,
    size: Point,
}

impl<'a> Graph<'a> {
    fn layout(workers: &[&'a Worker]) -> Self {
        let mut graph = Self {
            nodes: Vec::new(),
            root: [0.; 2],
            size: [0.; 2],
        };
        let mut column = 0;
        graph.root = graph.place(workers, None, &mut column, H / 2.);
        graph.size[0] = column as f32 * COLUMN;
        graph
    }

    // Give each branching child its own range of columns. Pack only leaves,
    // never a delegator, so a wire cannot cross an unrelated subtree.
    fn place(&mut self, workers: &[&'a Worker], id: Option<u64>, column: &mut usize, y: f32) -> Point {
        let start = *column;
        let (branches, leaves): (Vec<_>, Vec<_>) = workers
            .iter()
            .copied()
            .filter(|w| w.parent == id)
            .partition(|w| workers.iter().any(|child| child.parent == Some(w.id)));
        let mut children = Vec::new();
        for child in branches {
            let center = self.place(workers, Some(child.id), column, y + LEVEL);
            children.push((child, center, false));
        }
        let folded = leaves.len() > 5;
        let rows = if folded {
            let columns = ((leaves.len() as f32 / 2.).sqrt().ceil() as usize).max(2);
            leaves.len().div_ceil(columns)
        } else {
            1
        };
        for group in leaves.chunks(rows) {
            let x = (*column as f32 + 0.5) * COLUMN;
            for (index, &child) in group.iter().enumerate() {
                let cy = y + LEVEL + index as f32 * ROW;
                children.push((child, [x, cy], folded));
            }
            *column += 1;
        }
        let center = [(start + *column) as f32 * COLUMN / 2., y];
        for (worker, point, folded) in children {
            self.size[1] = self.size[1].max(point[1] + H / 2.);
            self.nodes.push(Node {
                worker,
                center: point,
                parent: center,
                folded,
            });
        }
        center
    }
}

#[derive(Clone, Copy, Debug)]
struct Camera {
    scale: f32,
    origin: Point,
}

impl Camera {
    fn fitted([w, h]: Point, size: Point) -> Self {
        let scale = ((w - 16.) / size[0]).min((h - 28.) / size[1]).clamp(0.01, 1.15);
        Self {
            scale,
            origin: [(w - size[0] * scale) / 2., (h - size[1] * scale) / 2.],
        }
    }

    fn project(self, [x, y]: Point) -> Point {
        [self.origin[0] + x * self.scale, self.origin[1] + y * self.scale]
    }

    fn zoom(mut self, factor: f32, anchor: Point) -> Self {
        let scale = (self.scale * factor).clamp(self.scale.min(0.18), 2.5);
        for (offset, p) in self.origin.iter_mut().zip(anchor) {
            *offset = p + (*offset - p) * scale / self.scale;
        }
        self.scale = scale;
        self
    }
}

#[derive(Default)]
pub(super) struct View {
    camera: Option<Camera>,
    drag: Option<Camera>,
}

impl View {
    pub(super) fn fit(&mut self) {
        self.camera = None;
        self.drag = None;
    }

    fn zoom(&mut self, camera: Camera, factor: f32, anchor: Point) {
        self.camera = Some(self.camera.unwrap_or(camera).zoom(factor, anchor));
    }
}

fn panel(s: &mut Screen) -> &mut View {
    &mut s.studio.dashboard.view
}

fn control(on: &Ground, label: &'static str, what: El, action: impl Fn(&mut Screen) + 'static) -> El {
    row()
        .h(28.)
        .min_w(28.)
        .px(7.)
        .center()
        .radius(look::radius::CONTROL)
        .role("button")
        .label(on.lang.text(label))
        .focusable(true)
        .hover_fill(on.hover())
        .press_fill(on.press())
        .cursor(Cursor::Pointer)
        .on_press(action)
        .child(what.a11y_hidden())
}

fn toolbar(on: &Ground, size: Point, camera: Camera, focus: Option<Point>) -> El {
    let mid = [size[0] / 2., size[1] / 2.];
    let words = |says: &'static str| text(on.lang.text(says)).font(look::medium(look::SMALL)).color(on.ink);
    let hint = crew::tr(on, "Drag to move, scroll to zoom", "ลากเพื่อเลื่อน เลื่อนล้อเพื่อซูม");
    let controls = row()
        .role("group")
        .label(crew::tr(on, "Zoom", "ซูม"))
        .padding(2.)
        .radius(8.)
        .items_center()
        .fill(on.said())
        .child(control(
            on,
            "ซูมออก",
            parts::icon(&icons::MINUS, on.ink),
            move |s| panel(s).zoom(camera, 0.8, mid),
        ))
        .child(
            row().w(38.).center().child(
                text(format!("{:.0}%", camera.scale * 100.))
                    .font(look::SMALL.features("\"tnum\""))
                    .color(on.ink),
            ),
        )
        .child(control(
            on,
            "ซูมเข้า",
            parts::icon(&icons::NEW, on.ink),
            move |s| panel(s).zoom(camera, 1.25, mid),
        ))
        .children(focus.map(|p| {
            control(
                on,
                "โฟกัสงานที่เลือก",
                words("โฟกัส"),
                move |s| {
                    let scale = camera.scale.max(1.);
                    panel(s).camera = Some(Camera {
                        scale,
                        origin: [mid[0] - p[0] * scale, mid[1] - p[1] * scale],
                    });
                },
            )
        }))
        .child(control(on, "แสดงทั้งกราฟ", words("พอดีจอ"), |s| panel(s).fit()));
    row()
        .w_full()
        .h(BAR)
        .px(14.)
        .pb(12.)
        .items_center()
        .child(
            row()
                .grow(1.)
                .w(0.)
                .pl(6.)
                .children((size[0] > 505.).then(|| small(hint, on.mute).truncate())),
        )
        .child(controls)
}

fn gestures(layer: El, camera: Camera) -> El {
    layer
        .on_drag(move |s: &mut Screen, d, _| {
            let view = panel(s);
            match d.phase {
                Phase::Down => view.drag = Some(view.camera.unwrap_or(camera)),
                Phase::Move | Phase::Up => {
                    if let Some(start) = view.drag {
                        if d.cancelled() {
                            view.camera = Some(start);
                        } else if d.dx.abs() + d.dy.abs() > 2. || view.camera.is_some() {
                            view.camera = Some(Camera {
                                origin: [start.origin[0] + d.dx, start.origin[1] + d.dy],
                                ..start
                            });
                        }
                    }
                    if d.phase == Phase::Up {
                        view.drag = None;
                    }
                }
            }
        })
        .on_magnify(move |s: &mut Screen, e, _| {
            panel(s).zoom(camera, 1. + e.delta, [e.x, e.y]);
            true
        })
        .on_wheel(move |s: &mut Screen, e, _| {
            let view = panel(s);
            if e.touch || e.precise && !e.mods.ctrl && !e.mods.cmd {
                let pos = view.camera.get_or_insert(camera);
                pos.origin[0] += e.dx;
                pos.origin[1] += e.dy;
            } else {
                view.zoom(camera, (e.dy * 0.004).clamp(-0.45, 0.45).exp(), [e.x, e.y]);
            }
            true
        })
}

fn wires(on: &Ground, graph: &Graph<'_>, camera: Camera, selected: Option<u64>, size: Point) -> El {
    let mut shape = Shape::new();
    // Draw shared trunks first, then trace the selected route over them.
    let mut path = Vec::new();
    let mut next = selected;
    while let Some(n) = graph.nodes.iter().find(|n| Some(n.worker.id) == next) {
        path.push(n.worker.id);
        next = n.worker.parent;
    }
    for highlight in [false, true] {
        for n in &graph.nodes {
            if path.contains(&n.worker.id) != highlight {
                continue;
            }
            let [x, y] = n.center;
            let [px, py] = n.parent;
            let start = [px, py + H / 2.];
            let turn = py + LEVEL / 2.;
            let (bend, end) = if n.folded {
                (x - W / 2. - TAP, [x - W / 2., y])
            } else {
                (x, [x, y - H / 2.])
            };
            let (ink, width) = if highlight {
                (on.selection(), 2.)
            } else {
                (on.icon_faint(), 1.)
            };
            let mut line = vec![start];
            if (bend - px).abs() > 0.5 {
                line.extend([[px, turn], [bend, turn]]);
            }
            if n.folded {
                line.push([bend, y]);
            }
            line.push(end);
            let line = line.into_iter().map(|p| camera.project(p)).collect::<Vec<_>>();
            shape = shape.stroke(line, width, ink);
        }
    }
    canvas(shape).absolute(0., 0.).size(size[0], size[1]).a11y_hidden()
}

fn card(team: &Team, n: &Node<'_>, camera: Camera, selected: bool) -> El {
    let on = team.on;
    let lang = on.lang;
    let w = n.worker;
    let id = w.id;
    let [x, y] = camera.project(n.center);
    let z = camera.scale;
    let parent = w.parent.map_or_else(|| "Waja".into(), |id| format!("#{id}"));
    let role = agents::name(team.s, w);
    let label = if lang.english() {
        format!("#{id}  {role} · from {parent} · L{}", w.depth)
    } else {
        format!("#{id}  {role} · จาก {parent} · L{}", w.depth)
    };
    let color = accent(on, w.status);
    let says = crew::doing(on, w.doing);
    let radius = (12. * z).min(14.);
    let ground = on.sheet();
    let node = row()
        .key(format!("swarm-node-{id}"))
        .role("button")
        .focusable(true)
        .label(label)
        .description(format!("{says} · {}", parts::honest(&w.task)))
        .on_press(move |s: &mut Screen| s.studio.dashboard.select(id))
        .absolute(x - W * z / 2., y - H * z / 2.)
        .size(W * z, H * z)
        .radius(radius)
        .items_center()
        .cursor(Cursor::Pointer);
    if z < 0.21 {
        return node.fill(color);
    }
    let node = node
        .fill(ground)
        .hover_fill(on.touched(ground))
        .press_fill(on.pressed(ground));
    let node = if selected {
        node.border(2., on.selection())
    } else {
        node.border(1., on.line)
    };
    if z < 0.65 {
        let body = row()
            .gap(4.)
            .center()
            .w_full()
            .child(crew::dot(color))
            .child(strong(format!("#{id}"), on.ink).truncate());
        return node.child(body.a11y_hidden());
    }
    let (face, badge) = (33. * z, (19. * z).clamp(14., 22.));
    // the badge reaches so far over the edge of the face
    let over = badge * 0.3;
    let badge = el()
        .absolute(face + over - badge, face + 2. * over - badge)
        .size(badge, badge)
        .radius(badge / 2.)
        .fill(color)
        .border(1.5, ground)
        .center()
        .child(rune::icon(crew::glyph(w.doing), badge * 0.6).color(on.paper));
    let duty = rune::tok::TextStyle::new((15.5 * z).clamp(12., 19.), 530.).lh((23. * z).max(17.));
    let state = rune::tok::TextStyle::new((14. * z).clamp(11., 17.), 530.).lh((21. * z).max(16.));
    let body = row()
        .w_full()
        .pl(9. * z)
        .pr(7. * z)
        .gap(11. * z - over)
        .items_center()
        .child(
            el().size(face + over, face + 2. * over)
                .child(team.face(w, face).absolute(0., over))
                .child(badge),
        )
        .child(
            col()
                .grow(1.)
                .w(0.)
                .child(
                    text(parts::honest(w.duty()))
                        .font(duty)
                        .color(on.ink)
                        .w_full()
                        .truncate(),
                )
                .child(text(says).font(state).color(color).w_full().truncate()),
        );
    node.child(body.a11y_hidden())
}

pub(super) fn surface(team: &Team, view: &View, workers: &[&Worker], selected: Option<u64>, panel_size: Point) -> El {
    let on = team.on;
    let graph = Graph::layout(workers);
    let size = [panel_size[0], (panel_size[1] - BAR).max(1.)];
    let camera = view.camera.unwrap_or_else(|| Camera::fitted(size, graph.size));
    let z = camera.scale;
    let [x, y] = camera.project(graph.root);
    let root = row()
        .absolute(x - W * z / 2., y - H * z / 2.)
        .size(W * z, H * z)
        .fill(on.ink)
        .center()
        .gap(9. * z)
        .clip_rounded((12. * z).min(14.))
        .child(art::bot(27. * z))
        .children((z >= 0.38).then(|| strong("Waja", on.paper)));
    let focus = graph
        .nodes
        .iter()
        .find(|n| Some(n.worker.id) == selected)
        .map(|n| n.center);
    let graph_area = el()
        .key("swarm-canvas")
        .w_full()
        .grow(1.)
        .h(0.)
        .clip_rounded(0.)
        .cursor(if view.drag.is_some() {
            Cursor::Grabbing
        } else {
            Cursor::Grab
        })
        .child(wires(on, &graph, camera, selected, size))
        .child(root)
        .children(
            graph
                .nodes
                .iter()
                .map(|n| card(team, n, camera, Some(n.worker.id) == selected)),
        );
    col()
        .w_full()
        .grow(1.)
        .h(0.)
        .child(gestures(graph_area, camera))
        .child(toolbar(on, size, camera, focus))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_edge_starts_at_its_real_parent_and_siblings_never_overlap() {
        let run = super::super::example(crate::language::Language::Thai);
        let graph = Graph::layout(&run.branch());
        assert_eq!(graph.nodes.len(), 32);
        for node in &graph.nodes {
            let expected = node.worker.parent.map_or(graph.root, |id| {
                graph.nodes.iter().find(|p| p.worker.id == id).unwrap().center
            });
            assert_eq!(node.parent, expected);
            assert!(node.center[1] >= node.parent[1] + LEVEL);
            for other in graph.nodes.iter().filter(|n| n.worker.id != node.worker.id) {
                assert!((node.center[0] - other.center[0]).abs() >= W || (node.center[1] - other.center[1]).abs() >= H);
            }
        }
    }
}
