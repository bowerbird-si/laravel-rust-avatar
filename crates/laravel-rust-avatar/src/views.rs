//! MiniJinja functions: `avatar_svg`, `avatar_base64` and `avatar_gravatar`.

use std::fmt::{self, Write as _};
use std::sync::Arc;

use crate::error::Error;
use laravel::view::minijinja::value::{Kwargs, Value, ValueKind};
use laravel::view::minijinja::{Environment, Error as TemplateError, ErrorKind};
use laravel_rust_avatar_core::{Avatar, AvatarFactory, BorderColor, Color, ImageFormat, Limit, Shape};
use tokio::sync::Semaphore;

type SharedFactory = Arc<Result<AvatarFactory, String>>;

/// The longest a color, shape or theme option may be, in bytes. A valid one is far shorter.
const MAX_OPTION_BYTES: usize = 128;
/// The longest a `font_family` option may be, in bytes.
const MAX_FONT_FAMILY_BYTES: usize = 256;

/// Registers the functions.
///
/// - `avatar_svg(name, **opts)`: the SVG, safe to print. PHP: `Avatar::create($name)->toSvg()`.
/// - `avatar_base64(name, **opts)`: a PNG data URI, rendered on the calling thread and not cached.
///   For cached images, pass `AvatarManager::to_base64`'s result to the view.
/// - `avatar_gravatar(name, **params)`: the Gravatar URL.
///
/// `opts` accepts `width`, `height`, `shape`, `background`, `foreground`, `border_size`,
/// `border_color`, `border_radius`, `chars`, `font_size`, `font_family`, `theme` and `responsive`.
///
/// The name and the options are checked against the limits before anything is copied or made for
/// them. An unknown option, a value of the wrong kind, and anything over a limit fail the
/// template with a message that says what is wrong.
pub(crate) fn register(env: &mut Environment<'static>, factory: SharedFactory, renders: Arc<Semaphore>) {
    let svg_factory = Arc::clone(&factory);
    env.add_function(
        "avatar_svg",
        move |name: Value, options: Kwargs| -> Result<Value, TemplateError> {
            let avatar = avatar(&svg_factory, name, &options)?;
            options.assert_all_used()?;
            Ok(Value::from_safe_string(avatar.to_svg()))
        },
    );

    let base64_factory = Arc::clone(&factory);
    let base64_renders = Arc::clone(&renders);
    env.add_function(
        "avatar_base64",
        move |name: Value, options: Kwargs| -> Result<Value, TemplateError> {
            let avatar = avatar(&base64_factory, name, &options)?;
            options.assert_all_used()?;
            // The permit lives until the image is drawn; a busy pool is a template error.
            let _permit = Arc::clone(&base64_renders)
                .try_acquire_owned()
                .map_err(|_| template("too many avatars are being rendered; try again shortly"))?;
            let uri = avatar
                .render()
                .and_then(|image| image.to_data_uri(ImageFormat::Png))
                .map_err(|error| template(&error.to_string()))?;
            Ok(Value::from(uri))
        },
    );

    let gravatar_factory = Arc::clone(&factory);
    env.add_function(
        "avatar_gravatar",
        move |name: Value, params: Kwargs| -> Result<Value, TemplateError> {
            let avatar = avatar(&gravatar_factory, name, &params)?;
            // A parameter's value is bounded before it is owned, and the parameters together
            // stay within the Gravatar limits.
            let budget = avatar.config().limits.max_gravatar_bytes;
            let mut pairs = Vec::new();
            for key in params.args() {
                if is_option(key) {
                    continue;
                }
                let value: Value = params.get(key)?;
                let mut text = UpTo {
                    text: String::new(),
                    left: budget,
                };
                if write!(text, "{value}").is_err() {
                    return Err(template(&format!("`{key}` is longer than {budget} bytes")));
                }
                pairs.push((key.to_owned(), text.text));
            }
            let url = avatar
                .to_gravatar_with(pairs)
                .map_err(|error| template(&error.to_string()))?;
            Ok(Value::from(url))
        },
    );
}

fn template(message: &str) -> TemplateError {
    TemplateError::new(ErrorKind::InvalidOperation, message.to_owned())
}

/// The options `avatar_svg` and `avatar_base64` take. `avatar_gravatar` applies them to the
/// avatar and passes every other keyword on as a Gravatar parameter.
const OPTIONS: [&str; 13] = [
    "width",
    "height",
    "shape",
    "background",
    "foreground",
    "border_size",
    "border_color",
    "border_radius",
    "chars",
    "font_size",
    "font_family",
    "theme",
    "responsive",
];

fn is_option(name: &str) -> bool {
    OPTIONS.contains(&name)
}

/// The avatar for a template call: the named avatar, then the keyword options.
fn avatar(factory: &SharedFactory, name: Value, options: &Kwargs) -> Result<Avatar, TemplateError> {
    if name.is_undefined() || name.is_none() {
        return Err(template("`name` is missing"));
    }
    let factory = match factory.as_ref() {
        Ok(factory) => factory,
        Err(message) => return Err(template(&format!("the avatar settings are invalid: {message}"))),
    };
    let mut avatar = named(factory, &name)?;
    avatar
        .check_limits()
        .map_err(|error| template(&error.to_string()))?;

    // The theme goes first, so an explicit color or shape wins over it.
    if let Some(theme) = text(options, "theme", MAX_OPTION_BYTES)? {
        avatar = avatar.set_theme(&theme);
    }
    let width = unsigned(options, "width")?;
    let height = unsigned(options, "height")?;
    match (width, height) {
        (Some(width), height) => avatar = avatar.set_dimension(width, height.unwrap_or(width)),
        (None, Some(height)) => {
            let width = avatar.width();
            avatar = avatar.set_dimension(width, height);
        }
        (None, None) => {}
    }
    if let Some(shape) = text(options, "shape", MAX_OPTION_BYTES)? {
        avatar = avatar.set_shape(
            shape
                .parse::<Shape>()
                .map_err(|error| template(&error.to_string()))?,
        );
    }
    if let Some(color) = text(options, "background", MAX_OPTION_BYTES)? {
        avatar = avatar.set_background(Color::parse(&color).map_err(|error| template(&error.to_string()))?);
    }
    if let Some(color) = text(options, "foreground", MAX_OPTION_BYTES)? {
        avatar = avatar.set_foreground(Color::parse(&color).map_err(|error| template(&error.to_string()))?);
    }
    if let Some(size) = unsigned(options, "border_size")? {
        let color = avatar.border().color.clone();
        avatar = avatar.set_border(size, color);
    }
    if let Some(color) = text(options, "border_color", MAX_OPTION_BYTES)? {
        let color = color
            .parse::<BorderColor>()
            .map_err(|error| template(&error.to_string()))?;
        let size = avatar.border().size;
        avatar = avatar.set_border(size, color);
    }
    if let Some(radius) = unsigned(options, "border_radius")? {
        avatar = avatar.set_border_radius(radius);
    }
    if let Some(chars) = unsigned(options, "chars")? {
        // The initials are made again for the new count, so one over the limit is refused first.
        let max = avatar.config().limits.max_chars;
        if chars > max {
            let error = Error::LimitExceeded {
                limit: Limit::Chars,
                actual: u64::from(chars),
                max: u64::from(max),
            };
            return Err(template(&error.to_string()));
        }
        avatar = avatar.set_chars(chars);
    }
    if let Some(size) = number(options, "font_size")? {
        avatar = avatar.set_font_size(size);
    }
    if let Some(family) = text(options, "font_family", MAX_FONT_FAMILY_BYTES)? {
        avatar = avatar.set_font_family(family);
    }
    if let Some(responsive) = flag(options, "responsive")? {
        avatar = avatar.set_responsive(responsive);
    }
    // The options can cross a limit, so the avatar is checked again.
    avatar
        .check_limits()
        .map_err(|error| template(&error.to_string()))?;
    Ok(avatar)
}

/// The avatar for `name`, with the name checked against the limit before anything is copied
/// for it.
fn named(factory: &AvatarFactory, value: &Value) -> Result<Avatar, TemplateError> {
    if let Some(name) = value.as_str() {
        return factory
            .try_create(name)
            .map_err(|error| template(&error.to_string()));
    }
    // A record, a sequence or a number is shown the way MiniJinja displays it. Its text is cut
    // off at the limit, so a longer one is refused without being formatted in full.
    let max = factory.config().limits.max_name_bytes;
    let mut text = UpTo {
        text: String::new(),
        left: max,
    };
    if write!(text, "{value}").is_err() {
        return Err(template(&format!("`name` is longer than {max} bytes")));
    }
    factory
        .try_create(text.text)
        .map_err(|error| template(&error.to_string()))
}

/// Writes into a string and stops with an error once it holds `left` bytes more.
struct UpTo {
    text: String,
    left: usize,
}

impl fmt::Write for UpTo {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let mut take = s.len().min(self.left);
        while !s.is_char_boundary(take) {
            take -= 1;
        }
        self.text.push_str(&s[..take]);
        self.left -= take;
        if take < s.len() {
            return Err(fmt::Error);
        }
        Ok(())
    }
}

/// The value of an option that was passed and is not `None`.
fn option(options: &Kwargs, name: &str) -> Result<Option<Value>, TemplateError> {
    let value: Option<Value> = options.get(name)?;
    Ok(value.filter(|value| !value.is_none() && !value.is_undefined()))
}

/// The text of an option, when it is text of at most `max` bytes. Nothing is copied for a
/// longer value.
fn text(options: &Kwargs, name: &str, max: usize) -> Result<Option<String>, TemplateError> {
    option(options, name)?.map_or(Ok(None), |value| {
        value
            .as_str()
            .filter(|text| text.len() <= max)
            .map(|text| Some(text.to_owned()))
            .ok_or_else(|| template(&format!("`{name}` must be text of at most {max} bytes")))
    })
}

fn number(options: &Kwargs, name: &str) -> Result<Option<f64>, TemplateError> {
    option(options, name)?.map_or(Ok(None), |value| {
        if value.kind() != ValueKind::Number {
            return Err(template(&format!("`{name}` must be a number")));
        }
        f64::try_from(value)
            .map(Some)
            .map_err(|_| template(&format!("`{name}` must be a number")))
    })
}

fn unsigned(options: &Kwargs, name: &str) -> Result<Option<u32>, TemplateError> {
    option(options, name)?.map_or(Ok(None), |value| {
        if value.kind() != ValueKind::Number {
            return Err(template(&format!("`{name}` must be a whole number")));
        }
        value
            .as_usize()
            .and_then(|number| u32::try_from(number).ok())
            .map(Some)
            .ok_or_else(|| template(&format!("`{name}` must be a whole number")))
    })
}

fn flag(options: &Kwargs, name: &str) -> Result<Option<bool>, TemplateError> {
    option(options, name)?.map_or(Ok(None), |value| {
        (value.kind() == ValueKind::Bool)
            .then(|| value.is_true())
            .map(Some)
            .ok_or_else(|| template(&format!("`{name}` must be true or false")))
    })
}
