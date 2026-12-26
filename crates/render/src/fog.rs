use formats::Bsp;

/// Fog as map makers describe it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fog {
    pub density: f32,
    pub color: [f32; 3],
    /// How much of it covers the sky, from 0 to 1.
    pub sky: f32,
}

impl Fog {
    /// `"fog" "density red green blue"`, as other engines read it.
    pub fn of(bsp: &Bsp) -> Self {
        let world = bsp.entities.first();
        let text = |key| world.and_then(|world| world.get(key));
        let number = |key| world.and_then(|world| world.number(key));
        let mut values = text("fog")
            .or(text("_fog"))
            .unwrap_or("")
            .split_whitespace()
            .map(|n| n.parse::<f32>().unwrap_or(0.0));
        Self {
            density: values.next().unwrap_or(0.0).max(0.0),
            color: std::array::from_fn(|_| values.next().unwrap_or(0.3)),
            sky: number("skyfog")
                .or(number("_skyfog"))
                .unwrap_or(0.5)
                .clamp(0.0, 1.0),
        }
    }

    /// Something between this fog and another, for a `part` from 0 to 1.
    pub fn blend(self, other: Self, part: f32) -> Self {
        let mix = |a: f32, b: f32| a + (b - a) * part;
        Self {
            density: mix(self.density, other.density),
            color: std::array::from_fn(|i| mix(self.color[i], other.color[i])),
            sky: mix(self.sky, other.sky),
        }
    }
}
