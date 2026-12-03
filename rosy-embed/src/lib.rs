#![doc = include_str!("../README.md")]
//!
//! ## What's here
//!
//! - [`rosy!`] and [`include_rosy!`], the macros (see [`rosy!`] for
//!   everything they accept);
//! - the Rosy value types a bound variable can have: [`RE`] (`f64`), [`ST`]
//!   (`String`), [`LO`] (`bool`), [`CM`] (complex), [`VE`] (`Vec<f64>`),
//!   [`DA`], [`CD`] and [`RosyValue`] (an untyped value).

// The macro names the runtime `::rosy_embed::__lib`; this makes that path
// work in this crate's own doc tests and tests too.
extern crate self as rosy_embed;

pub use rosy_lib::{CD, CM, DA, LO, RE, RosyValue, ST, VE};
pub use rosy_macros::{include_rosy, rosy};

/// The runtime the macros' generated code calls. Not part of the API.
#[doc(hidden)]
pub use rosy_lib as __lib;
