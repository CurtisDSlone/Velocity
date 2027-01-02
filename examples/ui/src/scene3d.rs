//! Perspective projection for [`Kind::Scene`](crate::Kind::Scene): turns boxes in space into
//! shaded, depth-sorted quads on a flat surface. It is plain arithmetic with no toolkit behind
//! it, so the window, a headless picture and the tests all draw the same thing.

/// A box in world space. Y is up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cuboid {
    pub center: [f32; 3],
    pub size: [f32; 3],
}

/// A camera orbiting `target`. `yaw` turns around the vertical axis and `pitch` raises the
/// camera above the horizon, both in radians.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
    pub target: [f32; 3],
}

/// One visible side of a box, already projected.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Face {
    pub points: [[f32; 2]; 4],
    /// Distance from the camera to the middle of the face.
    pub depth: f32,
    /// Index of the box this face belongs to.
    pub cuboid: usize,
    /// How lit the face is, from 0 to 1.
    pub light: f32,
}

type V = [f32; 3];

fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: V, b: V) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V, b: V) -> V {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn unit(a: V) -> V {
    let length = dot(a, a).sqrt().max(f32::EPSILON);
    [a[0] / length, a[1] / length, a[2] / length]
}

/// Points nearer than this are not drawn.
const NEAR: f32 = 0.05;
const LIGHT: V = [0.35, 0.85, 0.4];

impl Camera {
    /// A camera that looks at the middle of `cuboids` from far enough to see all of them.
    pub fn framing(cuboids: &[Cuboid], yaw: f32, pitch: f32) -> Self {
        let (mut low, mut high) = ([f32::MAX; 3], [f32::MIN; 3]);
        for cuboid in cuboids {
            for axis in 0..3 {
                low[axis] = low[axis].min(cuboid.center[axis] - cuboid.size[axis] / 2.0);
                high[axis] = high[axis].max(cuboid.center[axis] + cuboid.size[axis] / 2.0);
            }
        }
        if cuboids.is_empty() {
            (low, high) = ([-1.0; 3], [1.0; 3]);
        }
        let extent = sub(high, low);
        let radius = dot(extent, extent).sqrt() / 2.0;
        Self {
            yaw,
            pitch,
            distance: (radius * 2.6).max(4.0),
            target: [
                (low[0] + high[0]) / 2.0,
                (low[1] + high[1]) / 2.0,
                (low[2] + high[2]) / 2.0,
            ],
        }
    }

    /// The nearest camera at this angle from which every box fits inside `viewport` with a
    /// small margin.
    pub fn fitting(cuboids: &[Cuboid], yaw: f32, pitch: f32, viewport: [f32; 2]) -> Self {
        let mut camera = Self::framing(cuboids, yaw, pitch);
        let margin = 0.06 * viewport[1];
        let fits = |camera: &Self| {
            cuboids.iter().all(|cuboid| {
                (0..8).all(|corner| {
                    let sign = |bit: usize| if corner >> bit & 1 == 1 { 0.5 } else { -0.5 };
                    let point = [
                        cuboid.center[0] + sign(0) * cuboid.size[0],
                        cuboid.center[1] + sign(1) * cuboid.size[1],
                        cuboid.center[2] + sign(2) * cuboid.size[2],
                    ];
                    camera.project(point, viewport).is_some_and(|(at, _)| {
                        (margin..=viewport[0] - margin).contains(&at[0])
                            && (margin..=viewport[1] - margin).contains(&at[1])
                    })
                })
            })
        };
        // `framing` always fits, so search between there and very close.
        let (mut near, mut far) = (0.5, camera.distance);
        for _ in 0..24 {
            camera.distance = (near + far) / 2.0;
            if fits(&camera) {
                far = camera.distance;
            } else {
                near = camera.distance;
            }
        }
        camera.distance = far;
        camera
    }

    pub fn eye(&self) -> V {
        [
            self.target[0] + self.distance * self.pitch.cos() * self.yaw.sin(),
            self.target[1] + self.distance * self.pitch.sin(),
            self.target[2] + self.distance * self.pitch.cos() * self.yaw.cos(),
        ]
    }

    /// Where `point` lands on a `viewport` of `[width, height]`, with its distance in front of
    /// the camera. `None` when it is behind or too close.
    pub fn project(&self, point: V, viewport: [f32; 2]) -> Option<([f32; 2], f32)> {
        let eye = self.eye();
        let forward = unit(sub(self.target, eye));
        let right = unit(cross(forward, [0.0, 1.0, 0.0]));
        let up = cross(right, forward);
        let relative = sub(point, eye);
        let depth = dot(relative, forward);
        if depth <= NEAR {
            return None;
        }
        // A 45 degree vertical field of view.
        let focal = 0.5 * viewport[1] / (std::f32::consts::FRAC_PI_8).tan();
        Some((
            [
                viewport[0] / 2.0 + focal * dot(relative, right) / depth,
                viewport[1] / 2.0 - focal * dot(relative, up) / depth,
            ],
            depth,
        ))
    }

    /// The sides of `cuboids` that face the camera, farthest first, so drawing them in order
    /// puts nearer sides on top.
    pub fn faces(&self, cuboids: &[Cuboid], viewport: [f32; 2]) -> Vec<Face> {
        // Each side: its outward normal, then its corners as signs along x, y and z.
        const SIDES: [(V, [[f32; 3]; 4]); 6] = [
            (
                [1.0, 0.0, 0.0],
                [
                    [1.0, -1.0, -1.0],
                    [1.0, 1.0, -1.0],
                    [1.0, 1.0, 1.0],
                    [1.0, -1.0, 1.0],
                ],
            ),
            (
                [-1.0, 0.0, 0.0],
                [
                    [-1.0, -1.0, 1.0],
                    [-1.0, 1.0, 1.0],
                    [-1.0, 1.0, -1.0],
                    [-1.0, -1.0, -1.0],
                ],
            ),
            (
                [0.0, 1.0, 0.0],
                [
                    [-1.0, 1.0, -1.0],
                    [-1.0, 1.0, 1.0],
                    [1.0, 1.0, 1.0],
                    [1.0, 1.0, -1.0],
                ],
            ),
            (
                [0.0, -1.0, 0.0],
                [
                    [-1.0, -1.0, 1.0],
                    [-1.0, -1.0, -1.0],
                    [1.0, -1.0, -1.0],
                    [1.0, -1.0, 1.0],
                ],
            ),
            (
                [0.0, 0.0, 1.0],
                [
                    [1.0, -1.0, 1.0],
                    [1.0, 1.0, 1.0],
                    [-1.0, 1.0, 1.0],
                    [-1.0, -1.0, 1.0],
                ],
            ),
            (
                [0.0, 0.0, -1.0],
                [
                    [-1.0, -1.0, -1.0],
                    [-1.0, 1.0, -1.0],
                    [1.0, 1.0, -1.0],
                    [1.0, -1.0, -1.0],
                ],
            ),
        ];
        let eye = self.eye();
        let light = unit(LIGHT);
        let mut faces = Vec::new();
        for (index, cuboid) in cuboids.iter().enumerate() {
            let half = [
                cuboid.size[0] / 2.0,
                cuboid.size[1] / 2.0,
                cuboid.size[2] / 2.0,
            ];
            for (normal, corners) in SIDES {
                let middle = [
                    cuboid.center[0] + normal[0] * half[0],
                    cuboid.center[1] + normal[1] * half[1],
                    cuboid.center[2] + normal[2] * half[2],
                ];
                let toward_eye = sub(eye, middle);
                if dot(normal, toward_eye) <= 0.0 {
                    continue;
                }
                let mut points = [[0.0; 2]; 4];
                let mut visible = true;
                for (slot, corner) in points.iter_mut().zip(corners) {
                    let world = [
                        cuboid.center[0] + corner[0] * half[0],
                        cuboid.center[1] + corner[1] * half[1],
                        cuboid.center[2] + corner[2] * half[2],
                    ];
                    match self.project(world, viewport) {
                        Some((point, _)) => *slot = point,
                        None => visible = false,
                    }
                }
                if visible {
                    faces.push(Face {
                        points,
                        depth: dot(toward_eye, toward_eye).sqrt(),
                        cuboid: index,
                        light: 0.42 + 0.58 * dot(normal, light).max(0.0),
                    });
                }
            }
        }
        faces.sort_by(|a, b| b.depth.total_cmp(&a.depth));
        faces
    }
}

/// A filled, outlined quad of a finished drawing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quad {
    pub points: [[f32; 2]; 4],
    /// Red, green, blue and opacity.
    pub fill: [u8; 4],
    pub outline: [u8; 4],
    /// Index of the block this quad belongs to.
    pub block: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line {
    pub from: [f32; 2],
    pub to: [f32; 2],
    pub color: [u8; 4],
    pub width: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Label {
    /// The middle of the bottom edge of the text.
    pub at: [f32; 2],
    pub text: String,
}

/// A scene reduced to flat shapes, in the order to paint them: lines, then quads, then labels.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Drawing {
    pub lines: Vec<Line>,
    pub quads: Vec<Quad>,
    pub labels: Vec<Label>,
    /// Where the middle of each block landed, by block index. `None` if it is out of view.
    pub anchors: Vec<Option<[f32; 2]>>,
}

pub const BACKGROUND: [u8; 3] = [15, 17, 27];

impl Drawing {
    /// The block drawn on top at `point`.
    pub fn hit(&self, point: [f32; 2]) -> Option<usize> {
        self.quads
            .iter()
            .rev()
            .find(|quad| contains(&quad.points, point))
            .map(|quad| quad.block)
    }

    /// The drawing as a standalone SVG picture of the given size.
    pub fn svg(&self, viewport: [f32; 2]) -> String {
        let rgba = |c: [u8; 4]| {
            format!(
                "rgb({},{},{})\" opacity=\"{:.2}",
                c[0],
                c[1],
                c[2],
                c[3] as f32 / 255.0
            )
        };
        let [w, h] = viewport;
        let [r, g, b] = BACKGROUND;
        let mut out = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" viewBox=\"0 0 {w} {h}\">\n<rect width=\"{w}\" height=\"{h}\" fill=\"rgb({r},{g},{b})\"/>\n"
        );
        for line in &self.lines {
            out.push_str(&format!(
                "<line x1=\"{:.1}\" y1=\"{:.1}\" x2=\"{:.1}\" y2=\"{:.1}\" stroke-width=\"{}\" stroke=\"{}\"/>\n",
                line.from[0], line.from[1], line.to[0], line.to[1], line.width, rgba(line.color)
            ));
        }
        for quad in &self.quads {
            let points: Vec<String> = quad
                .points
                .iter()
                .map(|point| format!("{:.1},{:.1}", point[0], point[1]))
                .collect();
            out.push_str(&format!(
                "<polygon points=\"{}\" stroke=\"rgb({},{},{})\" fill=\"{}\"/>\n",
                points.join(" "),
                quad.outline[0],
                quad.outline[1],
                quad.outline[2],
                rgba(quad.fill)
            ));
        }
        for label in &self.labels {
            let text = label.text.replace('&', "&amp;").replace('<', "&lt;");
            out.push_str(&format!(
                "<text x=\"{:.1}\" y=\"{:.1}\" fill=\"white\" font-family=\"sans-serif\" font-size=\"13\" text-anchor=\"middle\">{text}</text>\n",
                label.at[0], label.at[1]
            ));
        }
        out.push_str("</svg>\n");
        out
    }
}

/// The box drawn on top at `point`, given faces in the order [`Camera::faces`] returns them.
pub fn hit(faces: &[Face], point: [f32; 2]) -> Option<usize> {
    faces
        .iter()
        .rev()
        .find(|face| contains(&face.points, point))
        .map(|face| face.cuboid)
}

/// Whether a convex quad contains a point: the point is on the same side of every edge.
fn contains(quad: &[[f32; 2]; 4], point: [f32; 2]) -> bool {
    let mut sign = 0.0f32;
    for index in 0..4 {
        let (a, b) = (quad[index], quad[(index + 1) % 4]);
        let side = (b[0] - a[0]) * (point[1] - a[1]) - (b[1] - a[1]) * (point[0] - a[0]);
        if side != 0.0 {
            if sign != 0.0 && side.signum() != sign {
                return false;
            }
            sign = side.signum();
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIEW: [f32; 2] = [800.0, 400.0];

    fn unit_box(x: f32) -> Cuboid {
        Cuboid {
            center: [x, 0.5, 0.0],
            size: [1.0, 1.0, 1.0],
        }
    }

    fn camera(yaw: f32) -> Camera {
        Camera {
            yaw,
            pitch: 0.5,
            distance: 8.0,
            target: [0.0, 0.5, 0.0],
        }
    }

    #[test]
    fn the_target_lands_in_the_middle_of_the_viewport() {
        let (point, depth) = camera(0.7)
            .project([0.0, 0.5, 0.0], VIEW)
            .expect("in front");
        assert!((point[0] - 400.0).abs() < 0.01 && (point[1] - 200.0).abs() < 0.01);
        assert!((depth - 8.0).abs() < 0.001);
    }

    #[test]
    fn a_point_behind_the_camera_is_not_projected() {
        let camera = camera(0.0);
        let eye = camera.eye();
        let behind = [eye[0], eye[1] + 2.0, eye[2] + 5.0];
        assert_eq!(camera.project(behind, VIEW), None);
    }

    #[test]
    fn a_box_shows_exactly_the_three_sides_that_face_the_camera() {
        let faces = camera(0.7).faces(&[unit_box(0.0)], VIEW);
        assert_eq!(faces.len(), 3);
        // The top is lit most.
        let brightest = faces.iter().map(|face| face.light).fold(0.0, f32::max);
        assert!(brightest > 0.9);
    }

    #[test]
    fn nearer_boxes_are_drawn_last_and_win_the_hit_test() {
        // Seen from +x, the box at x = 2 is in front of the box at x = 0.
        let camera = camera(std::f32::consts::FRAC_PI_2);
        let faces = camera.faces(&[unit_box(0.0), unit_box(2.0)], VIEW);
        assert_eq!(faces.last().map(|face| face.cuboid), Some(1));
        let (middle, _) = camera.project([2.5, 0.5, 0.0], VIEW).expect("in front");
        assert_eq!(hit(&faces, middle), Some(1));
        assert_eq!(hit(&faces, [5.0, 5.0]), None);
    }

    #[test]
    fn framing_and_fitting_keep_every_box_inside_the_viewport() {
        let boxes: Vec<Cuboid> = (0..12).map(|index| unit_box(index as f32 * 1.4)).collect();
        for yaw in [0.0, 0.6, 1.6, 3.1, 4.4] {
            let inside = |camera: &Camera| {
                let faces = camera.faces(&boxes, VIEW);
                faces.iter().flat_map(|face| face.points).all(|point| {
                    (0.0..=VIEW[0]).contains(&point[0]) && (0.0..=VIEW[1]).contains(&point[1])
                })
            };
            let loose = Camera::framing(&boxes, yaw, 0.45);
            let tight = Camera::fitting(&boxes, yaw, 0.45, VIEW);
            assert!(inside(&loose) && inside(&tight));
            assert!(tight.distance <= loose.distance);
            // Any closer and something would leave the margin.
            let mut closer = tight;
            closer.distance *= 0.8;
            assert!(!inside(&closer) || tight.distance < 1.0);
        }
    }
}
