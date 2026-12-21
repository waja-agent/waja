//! Graph positions are in world points. Only the camera transforms them into
//! viewport points, so links and native button hit targets always agree.
use super::{Ground, Screen, Status, Worker, accent, art, face, open, signal, small, strong};
use crate::look;
use rune::{Cursor, El, LineCap, Phase, Shape, canvas, col, el, row, text};

const W: f32 = 148.;
const H: f32 = 58.;
const COLUMN: f32 = W + 36.;
const ROW: f32 = H + 14.;
const LEVEL: f32 = H + 46.;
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
            let x = (*column as f32 + 0.5) * COLUMN + if folded { 10. } else { 0. };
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

fn control(on: &Ground, symbol: &str, label: &str, action: impl Fn(&mut Screen) + 'static) -> El {
    row()
        .h(32.)
        .min_w(32.)
        .px(7.)
        .center()
        .radius(7.)
        .role("button")
        .label(label.to_string())
        .focusable(true)
        .fill(on.field)
        .border(1., on.line)
        .hover_fill(on.touched(on.field))
        .cursor(Cursor::Pointer)
        .on_press(action)
        .child(strong(symbol.to_string(), on.ink).a11y_hidden())
}

fn toolbar(on: &Ground, size: Point, camera: Camera, focus: Option<Point>, active: usize) -> El {
    let lang = on.lang;
    let mid = [size[0] / 2., size[1] / 2.];
    row()
        .w_full()
        .h(34.)
        .gap(5.)
        .items_center()
        .child(
            row()
                .grow(1.)
                .w(0.)
                .items_center()
                .gap(6.)
                .children((size[0] > 425.).then(|| signal(on, if active > 0 { Status::Active } else { Status::Done })))
                .child(
                    small(
                        if size[0] > 505. {
                            if lang.english() {
                                format!("{active} running  ·  Drag to pan")
                            } else {
                                format!("ทำงาน {active} ตัว  ·  ลากเพื่อเลื่อนกราฟ")
                            }
                        } else if size[0] > 365. {
                            if lang.english() {
                                format!("{active} running")
                            } else {
                                format!("ทำงาน {active} ตัว")
                            }
                        } else {
                            String::new()
                        },
                        on.mute,
                    )
                    .grow(1.)
                    .w(0.)
                    .truncate(),
                ),
        )
        .child(control(on, "−", lang.text("ซูมออก"), move |s| {
            panel(s).zoom(camera, 0.8, mid)
        }))
        .child(strong(format!("{:.0}%", camera.scale * 100.), on.ink).w(43.))
        .child(control(on, "+", lang.text("ซูมเข้า"), move |s| {
            panel(s).zoom(camera, 1.25, mid)
        }))
        .children(focus.map(|p| {
            control(
                on,
                lang.text("โฟกัส"),
                lang.text("โฟกัสงานที่เลือก"),
                move |s| {
                    let scale = camera.scale.max(1.);
                    panel(s).camera = Some(Camera {
                        scale,
                        origin: [mid[0] - p[0] * scale, mid[1] - p[1] * scale],
                    });
                },
            )
        }))
        .child(control(
            on,
            lang.text("พอดีจอ"),
            lang.text("แสดงทั้งกราฟ"),
            |s| panel(s).fit(),
        ))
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
    let pitch = (24. * camera.scale).clamp(15., 36.);
    let mut x = camera.origin[0].rem_euclid(pitch);
    while x < size[0] {
        let mut y = camera.origin[1].rem_euclid(pitch);
        while y < size[1] {
            shape = shape.line([x, y], [x + 0.1, y], 1.6, LineCap::Round, on.mute.alpha(0.22));
            y += pitch;
        }
        x += pitch;
    }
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
            let (bend, end, wing) = if n.folded {
                (x - W / 2. - 19., [x - W / 2., y], [1., 0.])
            } else {
                (x, [x, y - H / 2.], [0., 1.])
            };
            let color = accent(on, n.worker.status);
            let trunk = if highlight { color } else { on.edge };
            let width = if highlight { 2.4 } else { 1.25 };
            let corner = [bend, turn];
            let mut line = vec![start, [px, turn], corner];
            if n.folded {
                line.push([bend, y]);
            }
            line.dedup();
            let from = camera.project(if n.folded { [bend, y] } else { corner });
            shape = shape.stroke(
                line.into_iter().map(|p| camera.project(p)).collect::<Vec<_>>(),
                width,
                trunk,
            );
            let [u, v] = camera.project(end);
            let a = (6. * camera.scale).clamp(2.5, 9.);
            let [dx, dy] = wing.map(|t| t * a);
            shape = shape.line(from, [u, v], width.max(1.65), LineCap::Butt, color).fill(
                vec![
                    [u, v],
                    [u - dx + dy * 0.63, v - dy - dx * 0.63],
                    [u - dx - dy * 0.63, v - dy + dx * 0.63],
                ],
                color,
            );
        }
    }
    canvas(shape).absolute(0., 0.).size(size[0], size[1]).a11y_hidden()
}

fn card(on: &Ground, n: &Node<'_>, camera: Camera, selected: bool) -> El {
    let lang = on.lang;
    let w = n.worker;
    let [x, y] = camera.project(n.center);
    let z = camera.scale;
    let parent = w.parent.map_or_else(|| "Waja".into(), |id| format!("#{id}"));
    let label = if lang.english() {
        format!("#{}  {} · from {parent} · L{}", w.id, lang.text(&w.role), w.depth)
    } else {
        format!("#{}  {} · จาก {parent} · L{}", w.id, lang.text(&w.role), w.depth)
    };
    let color = accent(on, w.status);
    let node = open(on, w, selected, "node", label)
        .absolute(x - W * z / 2., y - H * z / 2.)
        .size(W * z, H * z)
        .radius((10. * z).min(14.))
        .cursor(Cursor::Pointer);
    if z < 0.21 {
        return node.fill(color);
    }
    let body = if z < 0.65 {
        row()
            .gap(4.)
            .center()
            .w_full()
            .child(super::dot(color))
            .child(strong(format!("#{}", w.id), on.ink).truncate())
    } else {
        let font = rune::tok::TextStyle::new((13. * z).clamp(13., 19.), 600.).lh((18. * z).max(17.));
        let title = if z < 1. {
            format!("#{}   L{}", w.id, w.depth)
        } else {
            format!("#{}  {}", w.id, lang.text(&w.role))
        };
        let status = match w.status {
            Status::Checking => lang.text("ตรวจอยู่"),
            Status::Correcting => lang.text("กำลังแก้"),
            Status::Active if w.activity().starts_with("ใช้เครื่องมือ") => {
                lang.text("ใช้คำสั่ง")
            }
            Status::Active if w.activity() == "กำลังตอบ" => lang.text("กำลังตอบ"),
            Status::Active => lang.text("ทำงาน"),
            Status::Approval => lang.text("รออนุมัติ"),
            Status::Waiting => lang.text("รอผล"),
            Status::Done => w
                .verification()
                .map(|name| lang.text(name))
                .unwrap_or(lang.text("เสร็จ")),
            Status::Partial => lang.text(crate::words::STEP_PARTIAL),
            Status::Stopped => lang.text(crate::words::STEP_STOPPED),
            Status::Failed => w
                .verification()
                .map(|name| lang.text(name))
                .unwrap_or(lang.text("มีปัญหา")),
        };
        let subtitle = if z < 1. {
            status.to_string()
        } else {
            format!("L{} · {status}", w.depth)
        };
        row()
            .w_full()
            .px(7. * z)
            .gap(6. * z)
            .items_center()
            .children((z >= 0.70).then(|| face(w, 28. * z)))
            .child(
                col()
                    .grow(1.)
                    .w(0.)
                    .child(text(title).font(font).color(on.ink).w_full().truncate())
                    .child(
                        row()
                            .w_full()
                            .gap(4. * z)
                            .items_center()
                            .child(signal(on, w.status))
                            .child(text(subtitle).font(font).color(color).grow(1.).w(0.).truncate()),
                    ),
            )
    };
    node.child(body.a11y_hidden())
}

pub(super) fn surface(
    on: &Ground,
    view: &View,
    workers: &[&Worker],
    selected: Option<u64>,
    active: usize,
    panel_size: Point,
) -> El {
    let graph = Graph::layout(workers);
    let size = [panel_size[0], (panel_size[1] - 44.).max(1.)];
    let camera = view.camera.unwrap_or_else(|| Camera::fitted(size, graph.size));
    let z = camera.scale;
    let [x, y] = camera.project(graph.root);
    let root = row()
        .absolute(x - W * z / 2., y - H * z / 2.)
        .size(W * z, H * z)
        .radius(13. * z)
        .fill(on.ink)
        .center()
        .gap(8. * z)
        .clip_rounded(13. * z)
        .child(art::bot(30. * z))
        .children((z >= 0.38).then(|| strong(if z >= 0.7 { "Waja  ·  L0" } else { "Waja" }, on.paper)));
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
        .fill(look::toward(on.paper, on.field, 0.28))
        .clip_rounded(14.)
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
                .map(|n| card(on, n, camera, Some(n.worker.id) == selected)),
        );
    col()
        .grow(1.)
        .w(0.)
        .h_full()
        .radius(14.)
        .border(1., on.line)
        .child(gestures(graph_area, camera))
        .child(toolbar(on, size, camera, focus, active).px(8.).mb(6.).mt(4.))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_edge_starts_at_its_real_parent_and_siblings_never_overlap() {
        let run = super::super::example();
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
