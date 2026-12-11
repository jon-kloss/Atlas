//! A small macro for the fixed-number enums of this crate.

/// Declares a fieldless enum whose discriminants are stored in SQLite and in
/// lock files, with `ALL`, `value`, `from_value`, `From` and `TryFrom`.
///
/// The discriminants are part of the on-disk format: renumbering one is a
/// schema change. Every enum declared with this macro has a test pinning
/// each value.
macro_rules! numbered_enum {
    (
        $(#[$meta:meta])*
        $vis:vis enum $name:ident : $repr:ident {
            $( $(#[$vmeta:meta])* $variant:ident = $value:literal, )+
        }
    ) => {
        #[derive(
            Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord,
            serde::Serialize, serde::Deserialize,
        )]
        #[repr($repr)]
        $(#[$meta])*
        $vis enum $name {
            $( $(#[$vmeta])* $variant = $value, )+
        }

        impl $name {
            /// Every value, in numeric order.
            pub const ALL: [$name; [$($value),+].len()] = [$($name::$variant),+];

            /// The stored number.
            pub const fn value(self) -> $repr {
                self as $repr
            }

            /// The value stored as `v`, or `None` for an unknown number.
            pub const fn from_value(v: $repr) -> Option<Self> {
                match v {
                    $( $value => Some($name::$variant), )+
                    _ => None,
                }
            }
        }

        impl From<$name> for $repr {
            fn from(v: $name) -> $repr {
                v as $repr
            }
        }

        impl TryFrom<$repr> for $name {
            type Error = $crate::AtlasError;

            fn try_from(v: $repr) -> Result<Self, Self::Error> {
                Self::from_value(v).ok_or_else(|| {
                    $crate::AtlasError::Invalid(format!(
                        concat!("unknown ", stringify!($name), " value {}"),
                        v
                    ))
                })
            }
        }
    };
}

pub(crate) use numbered_enum;
