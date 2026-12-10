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
