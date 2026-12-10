use harfrust::{Buffer, Font, ShapeOptions, ShaperFont};

pub fn shape(text: &str, font: &Font) -> Buffer {
    let shaper_font = ShaperFont::new(font);

    let mut buffer = Buffer::new();
    buffer.push_str(text);
    buffer.guess_segment_properties();
    harfrust::shape(&shaper_font, &mut buffer, ShapeOptions::default())
        .expect("Failed to shape text");
    buffer
}

fn get_text_width(text: &str, font: &Font, font_size: f32) -> f32 {
    let glyphs = shape(text, font);
    let upem = font.units_per_em() as f32;
    let scale = font_size / upem;
    glyphs
        .glyph_positions()
        .iter()
        .map(|pos| pos.x_advance)
        .sum::<i32>() as f32
        * scale
}

/// Calculates the height that text would take up in a given font.
///
/// # Arguments
///
/// * `text`: The text to measure.
/// * `font_size`: The font size in pixels.
/// * `line_spacing`: The multiplier for the font's default line height to determine line spacing.
/// * `width`: A maximum width constraint for the text layout in pixels.
/// * `font`: The font instance (at the desired variation location).
///
/// # Returns
///
/// The height of the text in pixels.
pub fn measure_height_px(
    text: String,
    font_size: f32,
    line_spacing: f32,
    width: f32,
    font: &Font,
) -> Result<f32, Box<dyn std::error::Error>> {
    let line_metrics = font
        .metrics()
        .scaled_f32(font_size)
        .h_line()
        .unwrap_or_default();
    let line_height =
        (line_metrics.ascender - line_metrics.descender + line_metrics.line_gap) * line_spacing;

    let mut all_lines = Vec::new();
    for text_line in text.lines() {
        let mut lines = Vec::new();
        let mut current_line = String::new();

        // TODO: splitting whitespace may not be right for \t or other special characters.
        for word in text_line.split_whitespace() {
            let potential_line = if current_line.is_empty() {
                word.to_string()
            } else {
                format!("{} {}", current_line, word)
            };

            if get_text_width(&potential_line, font, font_size) <= width {
                current_line = potential_line;
            } else {
                let should_break_word = current_line.is_empty() || potential_line.contains(" ");

                if !current_line.is_empty() {
                    lines.push(current_line);
                }

                if should_break_word && get_text_width(word, font, font_size) > width {
                    let mut temp_word = String::new();
                    for c in word.chars() {
                        let next_temp_word = format!("{}{}", temp_word, c);
                        if !temp_word.is_empty()
                            && get_text_width(&next_temp_word, font, font_size) > width
                        {
                            lines.push(temp_word);
                            temp_word = c.to_string();
                        } else {
                            temp_word = next_temp_word;
                        }
                    }
                    current_line = temp_word;
                } else {
                    current_line = word.to_string();
                }
            }
        }
        if !current_line.is_empty() {
            lines.push(current_line);
        }
        all_lines.extend(lines);
    }

    let total_height = all_lines.len() as f32 * line_height;

    Ok(total_height)
}

#[cfg(test)]
mod tests {
    use harfrust::{Font, GlyphPosition};

    use crate::{
        assert_matches,
        measure::{measure_height_px, shape},
        testdata,
    };

    #[test]
    fn single_line_height() {
        let font = Font::new(testdata::ICON_FONT, 0).unwrap();
        let text = "Hello";
        let font_size = 16.0;
        let line_spacing = 1.33;
        let width = 100.0;

        let actual_height =
            measure_height_px(text.to_string(), font_size, line_spacing, width, &font).unwrap();
        let expected_height = 25.536001f32;
        assert_eq!(
            actual_height, expected_height,
            "Expected\n{expected_height}\n!= Actual\n{actual_height}",
        );
    }

    #[test]
    fn two_lines_height() {
        let font = Font::new(testdata::ICON_FONT, 0).unwrap();
        let text = "Hello\nWorld!";
        let font_size = 16.0;
        let line_spacing = 1.33;
        let width = 100.0;

        let actual_height =
            measure_height_px(text.to_string(), font_size, line_spacing, width, &font).unwrap();
        let expected_height = 51.072002f32;
        assert_eq!(
            actual_height, expected_height,
            "Expected\n{expected_height}\n!= Actual\n{actual_height}",
        );
    }

    #[test]
    fn multiple_lines_with_word_breaking_height() {
        let font = Font::new(testdata::ICON_FONT, 0).unwrap();
        let text = "Hello Looooooooooooooong World and some";
        let font_size = 16.0;
        let line_spacing = 1.33;
        let width = 100.0;

        let actual_height =
            measure_height_px(text.to_string(), font_size, line_spacing, width, &font).unwrap();
        let expected_height = 178.75201f32;
        assert_eq!(
            actual_height, expected_height,
            "Expected\n{expected_height}\n!= Actual\n{actual_height}",
        );
    }

    #[test]
    fn shaper_uses_location() {
        let font = Font::new(testdata::INCONSOLATA_FONT, 0).unwrap();

        let narrow_font = font.instance_builder().variations([("wdth", 50.0)]).build();
        let narrow_shape = shape("A", &narrow_font);
        assert_matches!(
            narrow_shape.glyph_positions(),
            [GlyphPosition { x_advance: 250, .. }]
        );

        let wide_font = font
            .instance_builder()
            .variations([("wdth", 200.0)])
            .build();
        let wide_shape = shape("A", &wide_font);
        assert_matches!(
            wide_shape.glyph_positions(),
            [GlyphPosition {
                x_advance: 1000,
                ..
            }]
        );
    }
}
