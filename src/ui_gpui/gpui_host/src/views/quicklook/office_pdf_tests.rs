use super::*;

#[test]
fn pdf_page_image_uses_absolute_width_inside_border() {
    for (page_w, image_w) in [(380.0, 378.0), (760.0, 758.0), (1900.0, 1898.0)] {
        let mut page = pdf_page_image(Arc::new(Image::empty()), page_w);
        assert_eq!(page.style().size.width, Some(px(image_w).into()));
        assert_eq!(page.style().size.height, None);
    }
}
