//! Basic planar geometry for estimating material requirements.

pub trait Shape {
    fn area(&self) -> f64;
}

pub struct Circle {
    pub radius: f64,
}

pub struct Rectangle {
    pub width: f64,
    pub height: f64,
}

pub struct Triangle {
    pub base: f64,
    pub height: f64,
}

impl Shape for Circle {
    fn area(&self) -> f64 {
        std::f64::consts::PI * self.radius * self.radius
    }
}

impl Shape for Rectangle {
    fn area(&self) -> f64 {
        self.width * self.height
    }
}

impl Shape for Triangle {
    fn area(&self) -> f64 {
        self.base * self.height / 2.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn area_formulas() {
        assert_eq!(Circle { radius: 1.0 }.area(), std::f64::consts::PI);
        assert_eq!(Rectangle { width: 3.0, height: 4.0 }.area(), 12.0);
        assert_eq!(Triangle { base: 6.0, height: 2.0 }.area(), 6.0);
    }
}

impl<T: Shape + ?Sized> Shape for &T {
    fn area(&self) -> f64 {
        (**self).area()
    }
}

impl<T: Shape + ?Sized> Shape for Box<T> {
    fn area(&self) -> f64 {
        (**self).area()
    }
}

/// Sum the areas of any iterable of shapes or shape references.
pub fn total_area<I>(shapes: I) -> f64
where
    I: IntoIterator,
    I::Item: Shape,
{
    shapes.into_iter().map(|shape| shape.area()).fold(0.0, |a, b| a + b)
}

use std::fmt;

impl fmt::Display for Circle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Circle(radius={})", self.radius)
    }
}

impl fmt::Display for Rectangle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Rectangle(width={}, height={})", self.width, self.height)
    }
}

impl fmt::Display for Triangle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Triangle(base={}, height={})", self.base, self.height)
    }
}

#[cfg(test)]
mod feature_tests {
    use super::*;

    #[test]
    fn sums_mixed_shapes() {
        let shapes: Vec<Box<dyn Shape>> = vec![
            Box::new(Rectangle { width: 2.0, height: 3.0 }),
            Box::new(Triangle { base: 4.0, height: 2.0 }),
        ];
        assert_eq!(total_area(&shapes), 10.0);
        let refs: Vec<&dyn Shape> = shapes.iter().map(Box::as_ref).collect();
        assert_eq!(total_area(refs.as_slice()), 10.0);
        assert_eq!(total_area(shapes), 10.0);
        assert_eq!(total_area(std::iter::empty::<&dyn Shape>()), 0.0);
    }

    #[test]
    fn formats_dimensions() {
        assert_eq!(Circle { radius: 2.5 }.to_string(), "Circle(radius=2.5)");
        assert_eq!(Rectangle { width: 3.0, height: 4.0 }.to_string(), "Rectangle(width=3, height=4)");
        assert_eq!(Triangle { base: 6.0, height: 2.5 }.to_string(), "Triangle(base=6, height=2.5)");
    }
}
