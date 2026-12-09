//! The MiniJinja functions, rendered through the application's view engine.

#![cfg(all(feature = "minijinja", feature = "bundled-fonts"))]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "integration tests fail on invalid setup"
)]

mod support;

use laravel::testing::prelude::*;
use laravel::view::view;
use laravel_rust_avatar::{
    AvatarConfig, AvatarFactory, AvatarServiceProvider, Color, ImageFormat, InitialsOptions, Shape,
};
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

fn app() -> Application {
    support::app_builder().create()
}

async fn render(app: &Application, template: &str, data: Value) -> laravel::Result<String> {
    app.scope(async || view(template, data).render().map(|html| html.as_str().to_owned()))
        .await
}

fn factory() -> AvatarFactory {
    AvatarFactory::new(AvatarConfig::laravel_defaults()).unwrap()
}

#[tokio::test]
async fn svg_function_prints_phps_svg_without_escaping_it() {
    let app = app();
    let rendered = render(&app, "tests::svg", json!({"name": "Andi Budiman"}))
        .await
        .unwrap();
    let expected = factory().create("Andi Budiman").to_svg();
    assert_eq!(rendered.trim(), expected);
    assert!(rendered.starts_with("<svg "), "the SVG was escaped: {rendered}");
}

#[tokio::test]
async fn keyword_options_are_the_setters() {
    let app = app();
    let rendered = render(&app, "tests::options", json!({"name": "Andi Budiman"}))
        .await
        .unwrap();
    let color = Color::parse("#123456").unwrap();
    let avatar = factory()
        .create("Andi Budiman")
        .set_dimension(96, 48)
        .set_shape(Shape::Square)
        .set_background(color)
        .set_foreground(Color::parse("white").unwrap())
        .set_border(2, Color::parse("black").unwrap())
        .set_border_radius(5)
        .set_chars(1)
        .set_font_size(20.0)
        .set_font_family("serif")
        .set_responsive(true);
    assert_eq!(rendered.trim(), avatar.to_svg());
}

#[tokio::test]
async fn height_alone_keeps_the_width() {
    let app = app();
    let rendered = render(&app, "tests::height", json!({"name": "Andi Budiman"}))
        .await
        .unwrap();
    let expected = factory().create("Andi Budiman").set_dimension(100, 48).to_svg();
    assert_eq!(rendered.trim(), expected);
}

#[tokio::test]
async fn the_theme_goes_first_so_an_explicit_option_wins() {
    let app = app();
    let rendered = render(&app, "tests::theme", json!({"name": "Andi Budiman"}))
        .await
        .unwrap();
    assert!(rendered.contains("fill=\"#123456\""), "{rendered}");
    // On its own the theme does change the colors.
    let themed = factory().create("Andi Budiman").set_theme("grayscale-light");
    assert!(!themed.to_svg().contains("fill=\"#123456\""));
    assert_ne!(themed.to_svg(), factory().create("Andi Budiman").to_svg());
}

#[tokio::test]
async fn base64_function_renders_a_png_data_uri_on_the_calling_thread() {
    let app = app();
    let rendered = render(&app, "tests::base64", json!({"name": "Andi Budiman"}))
        .await
        .unwrap();
    let expected = factory()
        .create("Andi Budiman")
        .render()
        .unwrap()
        .to_data_uri(ImageFormat::Png)
        .unwrap();
    assert_eq!(rendered.trim(), expected);
    assert!(rendered.starts_with("data:image/png;base64,"));
}

#[tokio::test]
async fn gravatar_function_adds_the_parameters() {
    let app = app();
    let rendered = render(&app, "tests::gravatar", json!({"name": "uyab.exe@gmail.com"}))
        .await
        .unwrap();
    // The engine escapes the `&` of a URL, as HTML needs.
    assert_eq!(
        rendered.trim(),
        "https://www.gravatar.com/avatar/db6f5ab11fb203026beb0e298930cc5a07080022e7cbb4c597b97321585df61b?d=identicon&amp;r=pg&amp;s=100"
    );
}

#[tokio::test]
async fn gravatar_function_applies_the_avatar_options_and_passes_the_rest() {
    let app = app();
    let rendered = render(
        &app,
        "tests::gravatar-options",
        json!({"name": "uyab.exe@gmail.com"}),
    )
    .await
    .unwrap();
    assert_eq!(
        rendered.trim(),
        "https://www.gravatar.com/avatar/db6f5ab11fb203026beb0e298930cc5a07080022e7cbb4c597b97321585df61b?d=identicon&amp;s=64"
    );
}

#[tokio::test]
async fn a_number_is_a_name() {
    let app = app();
    let rendered = render(&app, "tests::number-name", json!({})).await.unwrap();
    assert_eq!(rendered.trim(), factory().create("42").to_svg());
}

#[tokio::test]
async fn a_record_is_a_name_too() {
    let app = app();
    let rendered = render(&app, "tests::record-name", json!({"user": {"name": "Andi"}}))
        .await
        .unwrap();
    assert!(
        rendered.contains("<img src=\"data:image/png;base64,"),
        "{rendered}"
    );
}

#[tokio::test]
async fn bad_options_are_template_errors_that_name_the_option() {
    let app = app();
    let cases = [
        ("tests::unknown-option", "unknown keyword argument 'colour'"),
        ("tests::unknown-shape", "hexagon"),
        ("tests::wrong-type", "`width` must be a whole number"),
        ("tests::over-limit", "dimension limit exceeded"),
        ("tests::over-limit-chars", "chars limit exceeded"),
        ("tests::bool-width", "`width` must be a whole number"),
        ("tests::unknown-color", "nope"),
        ("tests::missing-name", "`name` is missing"),
    ];
    for (template, message) in cases {
        let error = render(&app, template, json!({"name": "Andi Budiman"}))
            .await
            .unwrap_err();
        assert!(error.to_string().contains(message), "{template}: {error}");
    }
}

#[tokio::test]
async fn a_long_option_is_refused_before_it_is_copied() {
    let app = app();
    let family = "f".repeat(257);
    let error = render(
        &app,
        "tests::long-family",
        json!({"name": "Andi Budiman", "family": family}),
    )
    .await
    .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("`font_family` must be text of at most 256 bytes"),
        "{error}"
    );
}

#[tokio::test]
async fn a_name_over_the_limit_is_refused_before_anything_is_made_for_it() {
    // The initials generator counts its calls: a name that is too long never reaches it, as a
    // string or as a record.
    let calls = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&calls);
    let provider = AvatarServiceProvider::new().generator(move |_: &str, _: &InitialsOptions| {
        seen.fetch_add(1, Ordering::SeqCst);
        String::from("X")
    });
    let app = support::app_builder_with(provider).create();
    let long = "a".repeat(16 * 1024 + 1);
    for data in [json!({"name": long}), json!({"name": {"notes": long}})] {
        let error = render(&app, "tests::three", data).await.unwrap_err();
        assert!(error.to_string().contains("name"), "{error}");
    }
    assert_eq!(
        calls.load(Ordering::SeqCst),
        0,
        "nothing was made for a refused name"
    );
    render(&app, "tests::three", json!({"name": "Andi Budiman"}))
        .await
        .unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 3, "once per function");
}

#[tokio::test]
async fn gravatar_parameters_are_bounded() {
    // Sorting is work that grows with the square of the count, and a value is copied only once
    // it is within the byte budget.
    let app = app();
    let error = render(&app, "tests::many-params", json!({"name": "Andi Budiman"}))
        .await
        .unwrap_err();
    assert!(
        error.to_string().contains("gravatar parameters limit exceeded"),
        "{error}"
    );
    let error = render(
        &app,
        "tests::long-param",
        json!({"name": "Andi Budiman", "value": "v".repeat(4097)}),
    )
    .await
    .unwrap_err();
    assert!(
        error.to_string().contains("`k` is longer than 4096 bytes"),
        "{error}"
    );
    let rendered = render(
        &app,
        "tests::long-param",
        json!({"name": "Andi Budiman", "value": "identicon"}),
    )
    .await
    .unwrap();
    // The URL is a plain string, so the view escapes it like any string.
    assert!(rendered.trim().ends_with("?k=identicon&amp;s=100"), "{rendered}");
}
