//! Produces Android Vector Drawable XML of icons in Google-style icon fonts

use super::{draw_glyph, get_pen, DrawOptions, DrawingInstructions, GlyphType};
use crate::{
    error::DrawSvgError,
    pathstyle::SvgPathStyle,
    xml_element::{is_valid_xml_name, XmlElement},
};

pub(super) fn draw_android_vector_drawable(
    di: DrawingInstructions,
    options: &DrawOptions,
) -> Result<String, DrawSvgError> {
    let mut pen = get_pen(di.viewbox, di.upem);
    let fill_color = options
        .fill_color
        // our input is rgba, VectorDrawablePath_fillColor takes #argb
        // https://developer.android.com/reference/android/R.styleable#VectorDrawablePath_fillColor
        .map(|c| c.rotate_right(8))
        .map(|c| format!("#{:08x}", c))
        .unwrap_or("@android:color/black".to_string());
    match di.glyph {
        GlyphType::Outline(glyph) => draw_glyph(glyph, options, &mut pen)?,
        GlyphType::Color(_glyph) => return Err(DrawSvgError::ColorGlyphNotSupported(di.glyph_id)),
    }

    let mut vector = XmlElement::new("vector")
        .with_attribute(
            "xmlns:android",
            "http://schemas.android.com/apk/res/android",
        )
        .with_attribute("android:width", format!("{}dp", di.glyph_width))
        .with_attribute("android:height", format!("{}dp", options.height))
        .with_attribute("android:viewportWidth", di.viewbox.width)
        .with_attribute("android:viewportHeight", di.viewbox.height)
        .with_child(
            XmlElement::new("path")
                .with_attribute("android:fillColor", fill_color)
                .with_attribute(
                    "android:pathData",
                    SvgPathStyle::Compact(2).write_svg_path(&pen.into_inner()),
                ),
        );

    for attr in &options.additional_attributes {
        let Some((name, raw_value)) = attr.split_once('=') else {
            return Err(DrawSvgError::ParseError(format!(
                "Invalid attribute: {attr}"
            )));
        };
        if !is_valid_xml_name(name) {
            return Err(DrawSvgError::ParseError(format!(
                "Invalid attribute: {attr}"
            )));
        }
        let value = raw_value
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .unwrap_or(raw_value);
        vector.add_attribute(name, value);
    }

    Ok(format!("{:#4}", vector))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw_icon::{DrawIcon, DrawOptions, DrawType, ViewBoxMode};
    use crate::{iconid, testdata};
    use skrifa::{FontRef, MetadataProvider};

    #[test]
    fn draw_mail_icon_xml() {
        let font = FontRef::new(testdata::ICON_FONT).unwrap();
        let loc = font.axes().location(&[
            ("wght", 400.0),
            ("opsz", 24.0),
            ("GRAD", 0.0),
            ("FILL", 1.0),
        ]);
        let options = DrawOptions::new(
            iconid::MAIL.clone(),
            24.0,
            (&loc).into(),
            SvgPathStyle::Compact(2),
            DrawType::AndroidVectorDrawable,
        );

        let actual_xml = font.draw_icon(&options).unwrap();
        assert_eq!(testdata::MAIL_XML.trim(), actual_xml);
    }

    #[test]
    fn draw_mail_icon_xml_viewbox() {
        let font = FontRef::new(testdata::ICON_FONT).unwrap();
        let loc = font.axes().location(&[
            ("wght", 400.0),
            ("opsz", 24.0),
            ("GRAD", 0.0),
            ("FILL", 1.0),
        ]);
        let options = DrawOptions {
            viewbox_mode: ViewBoxMode::UseHeight,
            ..DrawOptions::new(
                iconid::MAIL.clone(),
                24.0,
                (&loc).into(),
                SvgPathStyle::Compact(2),
                DrawType::AndroidVectorDrawable,
            )
        };

        let actual_xml = font.draw_icon(&options).unwrap();
        assert_eq!(testdata::MAIL_VIEWBOX_XML.trim(), actual_xml.trim());
    }

    #[track_caller]
    fn test_draw_xml(fill: Option<u32>, auto_mirror: bool, expected: &str) {
        let font = FontRef::new(testdata::ICON_FONT).unwrap();
        let loc = font.axes().location(&[
            ("wght", 400.0),
            ("opsz", 24.0),
            ("GRAD", 0.0),
            ("FILL", 1.0),
        ]);
        let options = DrawOptions {
            fill_color: fill,
            additional_attributes: if auto_mirror {
                vec!["android:autoMirrored=\"true\"".to_string()]
            } else {
                vec![]
            },
            ..DrawOptions::new(
                iconid::MAIL.clone(),
                24.0,
                (&loc).into(),
                SvgPathStyle::Unchanged(2),
                DrawType::AndroidVectorDrawable,
            )
        };

        let actual_svg = font.draw_icon(&options).unwrap();

        assert!(
            actual_svg.contains(expected),
            "expected '{}' in xml: {}",
            expected,
            actual_svg
        );
    }

    #[test]
    fn draw_mail_icon_with_fill() {
        // RRGGBBAA: red=0x11, green=0x22, blue=0x33, alpha=0xff
        test_draw_xml(None, false, "android:fillColor=\"@android:color/black\"");
        test_draw_xml(Some(0xfa), false, "android:fillColor=\"#fa000000\"");
        test_draw_xml(Some(0x12345678), false, "android:fillColor=\"#78123456\"");
    }

    #[test]
    fn draw_mail_icon_with_auto_mirror() {
        test_draw_xml(
            None,
            true,
            r#"<vector xmlns:android="http://schemas.android.com/apk/res/android"
    android:width="24dp"
    android:height="24dp"
    android:viewportWidth="960"
    android:viewportHeight="960"
    android:autoMirrored="true">
"#,
        );
    }

    fn assert_safe_android_xml_for_additional_attributes(additional_attributes: Vec<String>) {
        let font = FontRef::new(testdata::ICON_FONT).unwrap();
        let loc = font.axes().location(&[
            ("wght", 400.0),
            ("opsz", 24.0),
            ("GRAD", 0.0),
            ("FILL", 1.0),
        ]);
        let options = DrawOptions {
            additional_attributes,
            ..DrawOptions::new(
                iconid::MAIL.clone(),
                24.0,
                (&loc).into(),
                SvgPathStyle::Compact(2),
                DrawType::AndroidVectorDrawable,
            )
        };

        if let Ok(xml) = font.draw_icon(&options) {
            let doc = roxmltree::Document::parse(&xml)
                .unwrap_or_else(|e| panic!("expected valid XML, got error {e} for:\n{xml}"));
            for node in doc.descendants().filter(|n| n.is_element()) {
                let tag = node.tag_name().name();
                assert!(
                    matches!(tag, "vector" | "path"),
                    "unexpected injected element <{tag}> found in:\n{xml}"
                );
                assert_eq!(
                    node.attribute("onload"),
                    None,
                    "injected onload attribute on <{tag}> found in:\n{xml}"
                );
            }
        }
    }

    #[test]
    fn draw_xml_additional_attributes_prevents_name_injection() {
        assert_safe_android_xml_for_additional_attributes(vec![
            r#"foo" onload="evil()" x=y"#.to_string()
        ]);
        assert_safe_android_xml_for_additional_attributes(vec![
            r#"foo><script/><bar=baz"#.to_string()
        ]);
        assert_safe_android_xml_for_additional_attributes(vec![
            r#"android:tint" onload="evil()""#.to_string()
        ]);
        assert_safe_android_xml_for_additional_attributes(vec![r#"android:="value""#.to_string()]);
        assert_safe_android_xml_for_additional_attributes(vec![r#":foo="value""#.to_string()]);
        assert_safe_android_xml_for_additional_attributes(vec![r#"a:b:c="value""#.to_string()]);
    }

    #[test]
    fn draw_xml_additional_attributes_allows_custom_xml_names() {
        let font = FontRef::new(testdata::ICON_FONT).unwrap();
        let loc = font.axes().location(&[
            ("wght", 400.0),
            ("opsz", 24.0),
            ("GRAD", 0.0),
            ("FILL", 1.0),
        ]);
        let options = DrawOptions {
            additional_attributes: vec![
                r#"xmlns:android-dev="http://example.com/android-dev""#.to_string(),
                r#"android-dev:new-thing="true""#.to_string(),
            ],
            ..DrawOptions::new(
                iconid::MAIL.clone(),
                24.0,
                (&loc).into(),
                SvgPathStyle::Compact(2),
                DrawType::AndroidVectorDrawable,
            )
        };
        let xml = font.draw_icon(&options).unwrap();
        let doc = roxmltree::Document::parse(&xml).unwrap();
        assert_eq!(
            doc.root_element()
                .attribute(("http://example.com/android-dev", "new-thing")),
            Some("true")
        );
    }

    #[test]
    fn draw_xml_additional_attributes_prevents_value_injection() {
        assert_safe_android_xml_for_additional_attributes(vec![
            r##"android:tint="#000" onload="evil()""##.to_string(),
        ]);
        assert_safe_android_xml_for_additional_attributes(vec![
            r#"android:tint="x"><script/><vector a="y""#.to_string(),
        ]);
    }
}
