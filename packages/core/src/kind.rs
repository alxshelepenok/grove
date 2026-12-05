#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    G,
    W,
    D,
    Q,
    B,
    T,
    Y,
    A,
}

impl Kind {
    pub const ALL: [Kind; 8] = [
        Kind::G,
        Kind::W,
        Kind::D,
        Kind::Q,
        Kind::B,
        Kind::T,
        Kind::Y,
        Kind::A,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Kind::G => "g",
            Kind::W => "w",
            Kind::D => "d",
            Kind::Q => "q",
            Kind::B => "b",
            Kind::T => "t",
            Kind::Y => "y",
            Kind::A => "a",
        }
    }
}

impl std::str::FromStr for Kind {
    type Err = ();

    fn from_str(value: &str) -> Result<Kind, ()> {
        Ok(match value {
            "g" => Kind::G,
            "w" => Kind::W,
            "d" => Kind::D,
            "q" => Kind::Q,
            "b" => Kind::B,
            "t" => Kind::T,
            "y" => Kind::Y,
            "a" => Kind::A,
            _ => return Err(()),
        })
    }
}
