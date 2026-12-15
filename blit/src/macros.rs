/// defines a builder struct with chainable setters
///
/// - `new(field: Type, ...)` declares required constructor arguments
/// - `field: Type = value` declares a field with a default and a setter
/// - header and `where` bounds constrain the generated impls, never the struct
/// - `#[into]` makes a constructor argument or setter accept `impl Into<Type>`
/// - every field is public and has a setter, including constructor fields
/// - an empty `new()` also generates `Default`
///
/// ```
/// blit::builder! {
///     pub struct Container<'a, T>
///     where T: Copy,
///     {
///         new(elements: &'a [T]),
///         #[into]
///         border: Option<u8> = None,
///         gap: u16 = 0,
///     }
/// }
/// let container = Container::new(&[1, 2, 3])
///     .gap(4)
///     .border(1u8);
/// ```
#[macro_export]
macro_rules! builder {
    (
        $(#[$attribute:meta])* $visibility:vis struct $name:ident
        $(<$($generic:tt $(: $bound:path)?),+ $(,)?>)?
        $(where $($shared:ident: $shared_bound:path),+ $(,)?)? {
            new($($(#[$required_into:ident $(= $required_doc:literal)?])* $required:ident: $required_type:ty),* $(,)?),
            $(
                $(#[$setter:ident $(= $field_doc:literal)?])* $field:ident
                : $type:ty = $value:expr
            ),* $(,)?
        }
    ) => {
        $crate::builder!(@emit
            [[$(#[$attribute])*] [$visibility] $name
                [$($($generic $(: $bound)?,)+)?]
                [$($($shared: $shared_bound,)*)?]
                [$([$($required_into)*] [$($(#[doc = $required_doc])?)*] $required: $required_type,)*]
                [$( ([$($setter)*] [$($(#[doc = $field_doc])?)*] $field [$type] [$value]) )*]]
            [$($($generic,)+)?]
        );
    };
    (@emit [[$($attributes:tt)*] [$visibility:vis] $name:ident
        [$($generics:tt)*] [$($shared:ident: $shared_bound:path,)*]
        [$([$($required_into:ident)*] [$($required_doc:tt)*] $required:ident: $required_type:ty,)*]
        [$( ([$($setter:ident)*] [$($field_doc:tt)*] $field:ident [$type:ty] [$value:expr]) )*]] [$($arguments:tt)*]
    ) => {
        $($attributes)*
        $visibility struct $name<$($arguments)*> {
            $($($required_doc)* pub $required: $required_type,)*
            $($($field_doc)* pub $field: $type,)*
        }
        impl<$($generics)*> $name<$($arguments)*>
        where $($shared: $shared_bound,)* {
            #[doc = concat!("creates a new [`", stringify!($name), "`]")]
            $visibility fn new($($required: $crate::builder!(@type [$($required_into)*] $required_type)),*) -> Self {
                Self { $($required: $required.into(),)* $($field: $value,)* }
            }
            $(
                #[doc = concat!("sets [`Self::", stringify!($required), "`]")]
                $visibility fn $required(mut self, value: $crate::builder!(@type [$($required_into)*] $required_type)) -> Self {
                    self.$required = value.into();
                    self
                }
            )*
            $(
                #[doc = concat!("sets [`Self::", stringify!($field), "`]")]
                $visibility fn $field(mut self, value: $crate::builder!(@type [$($setter)*] $type)) -> Self {
                    self.$field = value.into();
                    self
                }
            )*
        }
        $crate::builder!(@default $name [$($generics)*] [$($arguments)*] [$($shared: $shared_bound,)*]; $($required),*);
    };
    (@type [doc $($rest:ident)*] $type:ty) => { $crate::builder!(@type [$($rest)*] $type) };
    (@type [into $($rest:ident)*] $type:ty) => { impl ::core::convert::Into<$crate::builder!(@type [$($rest)*] $type)> };
    (@type [] $type:ty) => { $type };
    (@default $name:ident [$($generics:tt)*] [$($arguments:tt)*] [$($shared:ident: $shared_bound:path,)*];) => {
        impl<$($generics)*> Default for $name<$($arguments)*>
        where $($shared: $shared_bound,)* {
            fn default() -> Self { Self::new() }
        }
    };
    (@default $name:ident $generics:tt $arguments:tt $shared:tt;
        $required:ident $(, $rest:ident)*) => {};
}

/// defines a bitflags tuple struct
///
/// ```
/// blit::flags! {
///     pub Modifiers(u8) {
///         SHIFT = 1 << 0,
///         CONTROL = 1 << 1,
///     }
/// }
/// let flags = Modifiers::SHIFT | Modifiers::CONTROL;
/// assert!(flags.contains(Modifiers::SHIFT));
/// assert_eq!(flags & !Modifiers::SHIFT, Modifiers::CONTROL);
/// ```
#[macro_export]
macro_rules! flags {
    (
        $(#[$attribute:meta])* $visibility:vis $name:ident($type:ty) {
            $(
                $(#[$flag_attribute:meta])* $flag:ident = $value:expr
            ),* $(,)?
        }
    ) => {
        #[repr(transparent)]
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
        $(#[$attribute])*
        $visibility struct $name(pub $type);

        impl $name {
            pub const NONE: Self = Self(0);
            $(
                $(#[$flag_attribute])*
                pub const $flag: Self = Self($value);
            )*

            pub const fn is_empty(self) -> bool {
                self.0 == 0
            }

            pub const fn contains(self, other: Self) -> bool {
                self.0 & other.0 == other.0
            }

            pub const fn intersects(self, other: Self) -> bool {
                self.0 & other.0 != 0
            }
        }

        impl ::core::ops::BitOr for $name {
            type Output = Self;

            fn bitor(self, other: Self) -> Self {
                Self(self.0 | other.0)
            }
        }

        impl ::core::ops::BitOrAssign for $name {
            fn bitor_assign(&mut self, other: Self) {
                self.0 |= other.0;
            }
        }

        impl ::core::ops::BitAnd for $name {
            type Output = Self;

            fn bitand(self, other: Self) -> Self {
                Self(self.0 & other.0)
            }
        }

        impl ::core::ops::BitAndAssign for $name {
            fn bitand_assign(&mut self, other: Self) {
                self.0 &= other.0;
            }
        }

        impl ::core::ops::Not for $name {
            type Output = Self;

            fn not(self) -> Self {
                Self(!self.0)
            }
        }
    };
}
