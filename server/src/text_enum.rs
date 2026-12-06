//! Enums stored as text: a status column and the API value are the same
//! snake_case string.

/// A status that isn't one of the column's values. The table's CHECK
/// constraint rules it out, so this is a bug.
#[derive(Debug, thiserror::Error)]
#[error("unknown status {0:?}")]
pub struct UnknownStatus(pub(crate) String);

/// `as_str`, `is_finished` (anything but pending or running), and
/// `TryFrom<String>` for reading the column.
macro_rules! text_enum {
    ($name:ident { $($variant:ident => $text:literal),+ $(,)? }) => {
        impl $name {
            pub fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $text),+
                }
            }

            pub fn is_finished(self) -> bool {
                !matches!(self.as_str(), "pending" | "running")
            }
        }

        impl TryFrom<String> for $name {
            type Error = $crate::text_enum::UnknownStatus;

            fn try_from(text: String) -> Result<Self, Self::Error> {
                match text.as_str() {
                    $($text => Ok(Self::$variant),)+
                    _ => Err($crate::text_enum::UnknownStatus(text)),
                }
            }
        }
    };
}

pub(crate) use text_enum;
