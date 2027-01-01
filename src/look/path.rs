//! Outlines as plain numbers, which whoever paints turns into its own paths.

use serde::Deserialize;

/// Two columns and a shift, as `matrix()` in CSS.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Affine(pub [f64; 6]);

pub type Point = [f64; 2];

impl Affine {
    pub const IDENTITY: Self = Self([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);

    /// `inner` happens first.
    fn then(self, inner: [f64; 6]) -> Self {
        let (a, b) = (self.0, inner);
        Self([
            a[0] * b[0] + a[2] * b[1],
            a[1] * b[0] + a[3] * b[1],
            a[0] * b[2] + a[2] * b[3],
            a[1] * b[2] + a[3] * b[3],
            a[0] * b[4] + a[2] * b[5] + a[4],
            a[1] * b[4] + a[3] * b[5] + a[5],
        ])
    }

    pub fn shift(self, x: f64, y: f64) -> Self {
        self.then([1.0, 0.0, 0.0, 1.0, x, y])
    }

    pub fn scale(self, x: f64, y: f64) -> Self {
        self.then([x, 0.0, 0.0, y, 0.0, 0.0])
    }

    pub fn turn(self, angle: f64) -> Self {
        let (sin, cos) = angle.sin_cos();
        self.then([cos, sin, -sin, cos, 0.0, 0.0])
    }

    pub fn at(self, [x, y]: Point) -> Point {
        let m = self.0;
        [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]]
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Piece<T = f64> {
    Move([T; 2]),
    Line([T; 2]),
    Quad([T; 2], [T; 2]),
    Cubic([T; 2], [T; 2], [T; 2]),
    Close,
}

impl Piece {
    /// The same piece in other numbers.
    pub fn map<T: Copy>(self, number: impl Fn(f64) -> T) -> Piece<T> {
        let point = |[x, y]: Point| [number(x), number(y)];
        match self {
            Self::Move(a) => Piece::Move(point(a)),
            Self::Line(a) => Piece::Line(point(a)),
            Self::Quad(a, b) => Piece::Quad(point(a), point(b)),
            Self::Cubic(a, b, c) => Piece::Cubic(point(a), point(b), point(c)),
            Self::Close => Piece::Close,
        }
    }
}

/// Closed outlines that are filled by the non-zero rule.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(try_from = "String")]
pub struct Path(pub Vec<Piece>);

impl Path {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn polygon(points: impl IntoIterator<Item = Point>) -> Self {
        let mut path = Self::default();
        for point in points {
            path.0.push(if path.is_empty() {
                Piece::Move(point)
            } else {
                Piece::Line(point)
            });
        }
        if !path.is_empty() {
            path.0.push(Piece::Close);
        }
        path
    }

    /// Adds a circle around 0, 0. Against the clock it cuts a hole.
    pub fn circle(&mut self, m: Affine, radius: f64, hole: bool) {
        // Four curves that stay within 0.03 % of a circle
        const K: f64 = 0.552_284_75;
        let way = if hole { -1.0 } else { 1.0 };
        let at = |x: f64, y: f64| m.at([x * radius, y * radius * way]);
        self.0.push(Piece::Move(at(1.0, 0.0)));
        for (x, y) in [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0f64)] {
            self.0.push(Piece::Cubic(
                at(x - y * K, y + x * K),
                at(x * K - y, y * K + x),
                at(-y, x),
            ));
        }
        self.0.push(Piece::Close);
    }

    /// Adds another outline, moved by `m`.
    pub fn add(&mut self, other: &Self, m: Affine) {
        self.0.extend(other.0.iter().map(|piece| match *piece {
            Piece::Move(a) => Piece::Move(m.at(a)),
            Piece::Line(a) => Piece::Line(m.at(a)),
            Piece::Quad(a, b) => Piece::Quad(m.at(a), m.at(b)),
            Piece::Cubic(a, b, c) => Piece::Cubic(m.at(a), m.at(b), m.at(c)),
            Piece::Close => Piece::Close,
        }));
    }

    /// One closed outline of an SVG, made of `M` and `C` with absolute places,
    /// which goes around with the clock whatever way it was drawn.
    fn from_svg(text: &str) -> Option<Self> {
        let numbers: Option<Vec<f64>> = text
            .strip_prefix('M')?
            .strip_suffix('Z')?
            .split([' ', 'C'])
            .map(|number| number.parse().ok())
            .collect();
        let points: Vec<Point> = numbers?.chunks(2).map(|p| [p[0], p[1]]).collect();
        if points.len() % 3 != 1 {
            return None;
        }
        let area: f64 = points
            .iter()
            .zip(points.iter().cycle().skip(1))
            .map(|(a, b)| a[0] * b[1] - b[0] * a[1])
            .sum();
        let points: Vec<Point> = if area < 0.0 {
            points.into_iter().rev().collect()
        } else {
            points
        };
        let mut path = vec![Piece::Move(points[0])];
        path.extend(
            points[1..]
                .chunks(3)
                .map(|c| Piece::Cubic(c[0], c[1], c[2])),
        );
        path.push(Piece::Close);
        Some(Self(path))
    }
}

impl TryFrom<String> for Path {
    type Error = &'static str;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        Self::from_svg(&text).ok_or("not an outline of M and C")
    }
}
