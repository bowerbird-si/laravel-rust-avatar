//! Immutable factory holding validated configuration, themes, loaded fonts, and the initials generator.

use std::fmt;
use std::sync::Arc;

use crate::avatar::Avatar;
use crate::config::AvatarConfig;
use crate::error::Error;
use crate::font::{Font, FontSource};
use crate::initials::{DefaultGenerator, InitialsGenerator};

pub(crate) struct FactoryInner {
    pub config: AvatarConfig,
    pub default_font: Option<Font>,
    pub fonts: Vec<Font>,
    pub theme_fonts: Vec<(String, Vec<Font>)>,
    pub generator: Arc<dyn InitialsGenerator>,
}

/// Immutable, thread-safe (`Send + Sync`) avatar factory.
///
/// Validates configuration and loads configured fonts once at construction time, then creates
/// independent owned [`Avatar`] values via [`AvatarFactory::create`].
///
/// PHP equivalent: `new Laravolt\Avatar\Avatar($config)`.
#[derive(Clone)]
pub struct AvatarFactory {
    inner: Arc<FactoryInner>,
    custom_generator: bool,
}

impl fmt::Debug for AvatarFactory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AvatarFactory")
            .field("config", &self.inner.config)
            .field("loaded_fonts", &self.inner.fonts.len())
            .field("custom_generator", &self.custom_generator)
            .finish()
    }
}

impl AvatarFactory {
    /// Creates a new factory from `config`, validating limits and loading configured fonts eagerly.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Config`], [`Error::LimitExceeded`], [`Error::Font`], or [`Error::Io`]
    /// if the configuration or any configured font path is invalid.
    pub fn new(config: AvatarConfig) -> Result<Self, Error> {
        config.validate()?;

        let default_font = FontSource::Bundled.resolve(&config.limits)?;
        let mut fonts = Vec::with_capacity(config.fonts.len());
        for src in &config.fonts {
            if let Some(font) = src.resolve(&config.limits)? {
                fonts.push(font);
            }
        }

        let mut theme_fonts = Vec::new();
        for (name, theme) in config.themes.iter() {
            if let Some(tfonts) = &theme.fonts {
                let mut resolved = Vec::with_capacity(tfonts.len());
                for src in tfonts {
                    if let Some(font) = src.resolve(&config.limits)? {
                        resolved.push(font);
                    }
                }
                theme_fonts.push((name.to_owned(), resolved));
            }
        }

        Ok(Self {
            inner: Arc::new(FactoryInner {
                config,
                default_font,
                fonts,
                theme_fonts,
                generator: Arc::new(DefaultGenerator::new()),
            }),
            custom_generator: false,
        })
    }

    /// Replaces the initials generator. PHP equivalent: `Avatar::setGenerator`.
    #[doc(alias = "setGenerator")]
    #[must_use]
    pub fn with_generator(self, generator: impl InitialsGenerator) -> Self {
        let prev = &self.inner;
        Self {
            inner: Arc::new(FactoryInner {
                config: prev.config.clone(),
                default_font: prev.default_font.clone(),
                fonts: prev.fonts.clone(),
                theme_fonts: prev.theme_fonts.clone(),
                generator: Arc::new(generator),
            }),
            custom_generator: true,
        }
    }

    /// Returns the base [`AvatarConfig`].
    #[must_use]
    pub fn config(&self) -> &AvatarConfig {
        &self.inner.config
    }

    /// Creates an owned [`Avatar`] for `name`, resolving the theme, colors, font, and initials.
    ///
    /// PHP equivalent: `Avatar::create($name)`.
    pub fn create(&self, name: impl Into<String>) -> Avatar {
        Avatar::from_factory(Arc::clone(&self.inner), name.into())
    }
}
