pub mod card;
#[allow(clippy::module_inception)]
pub mod resolver;

pub use card::{
    to_card_view_model, to_card_view_model_with_access, to_card_view_model_with_favorite,
};
pub use resolver::{server_local_minutes, WidgetResolver};
