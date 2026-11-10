use pathfinder_color::ColorU;
use warp_core::ui::theme::color::CustomDetails;
use warp_core::ui::theme::{
    AnsiColor, AnsiColors, Details, Fill, SemanticColors, Surfaces, SyntaxPalette, TerminalColors,
    TextColors, WarpTheme,
};

const DARK_MODE_NORMAL_COLORS: AnsiColors = AnsiColors::new(
    AnsiColor::from_u32(0x292E30FF),
    AnsiColor::from_u32(0xEF7770FF),
    AnsiColor::from_u32(0x0BD689FF),
    AnsiColor::from_u32(0xE9AE68FF),
    AnsiColor::from_u32(0x79B9E8FF),
    AnsiColor::from_u32(0xB9A0F5FF),
    AnsiColor::from_u32(0x8DDCC0FF),
    AnsiColor::from_u32(0xF1F0E9FF),
);
const DARK_MODE_BRIGHT_COLORS: AnsiColors = AnsiColors::new(
    AnsiColor::from_u32(0x626B69FF),
    AnsiColor::from_u32(0xF59A94FF),
    AnsiColor::from_u32(0x72DDB0FF),
    AnsiColor::from_u32(0xE9B58DFF),
    AnsiColor::from_u32(0x9BCDF0FF),
    AnsiColor::from_u32(0xC6A0F6FF),
    AnsiColor::from_u32(0xA8E6D2FF),
    AnsiColor::from_u32(0xFFFFFFFF),
);

const LIGHT_MODE_NORMAL_COLORS: AnsiColors = AnsiColors::new(
    AnsiColor::from_u32(0x202722FF),
    AnsiColor::from_u32(0xC43D37FF),
    AnsiColor::from_u32(0x087D50FF),
    AnsiColor::from_u32(0xA96516FF),
    AnsiColor::from_u32(0x286EADFF),
    AnsiColor::from_u32(0x7652BBFF),
    AnsiColor::from_u32(0x277D68FF),
    AnsiColor::from_u32(0xDCDDD5FF),
);
const LIGHT_MODE_BRIGHT_COLORS: AnsiColors = AnsiColors::new(
    AnsiColor::from_u32(0x929A92FF),
    AnsiColor::from_u32(0xD9534FFF),
    AnsiColor::from_u32(0x087D50FF),
    AnsiColor::from_u32(0xA35C2EFF),
    AnsiColor::from_u32(0x4A8AC8FF),
    AnsiColor::from_u32(0x8157B9FF),
    AnsiColor::from_u32(0x3E9A84FF),
    AnsiColor::from_u32(0xFFFFFFFF),
);

pub(super) fn light_mode_colors() -> TerminalColors {
    TerminalColors::new(LIGHT_MODE_NORMAL_COLORS, LIGHT_MODE_BRIGHT_COLORS)
}

pub(super) fn dark_mode_colors() -> TerminalColors {
    TerminalColors::new(DARK_MODE_NORMAL_COLORS, DARK_MODE_BRIGHT_COLORS)
}

/// Default bundled themes
pub fn dark_theme() -> WarpTheme {
    WarpTheme::new(
        Fill::Solid(ColorU::from_u32(0x090A0CFF)),
        ColorU::from_u32(0xF1F0E9FF),
        Fill::Solid(ColorU::from_u32(0x0BD689FF)),
        Some(Fill::Solid(ColorU::from_u32(0x24E6A0FF))),
        Some(Details::Darker),
        dark_mode_colors(),
        None,
        Some("Coconut Dark".to_string()),
    )
    .with_surfaces(Surfaces {
        sidebar: rgb(0x0F1113),
        editor: rgb(0x111315),
        panel: rgb(0x17191B),
        elevated: rgb(0x1D2022),
        hover: rgb(0x232729),
        border: rgb(0x292E30),
        selection: rgb(0x103B2D),
    })
    .with_text(TextColors {
        primary: rgb(0xF1F0E9),
        secondary: rgb(0x9BA5A1),
        muted: rgb(0x626B69),
    })
    .with_syntax(SyntaxPalette {
        keyword: rgb(0xC6A0F6),
        function: rgb(0x72DDB0),
        string: rgb(0xE9B58D),
        number: rgb(0xE6A46A),
        variable: rgb(0xEAE6DC),
        type_: rgb(0x8DDCC0),
        comment: rgb(0x626B69),
        property: rgb(0x79B9E8),
        tag: rgb(0xEF7770),
        punctuation: rgb(0x626B69),
    })
    .with_semantic(SemanticColors {
        success: rgb(0x0BD689),
        warning: rgb(0xE9AE68),
        error: rgb(0xEF7770),
        info: rgb(0x79B9E8),
        modified: rgb(0xE6A46A),
    })
}

pub fn light_theme() -> WarpTheme {
    let details = CustomDetails {
        sub_text_opacity: 65,
        hint_text_opacity: 45,
        ..CustomDetails::lighter_details()
    };
    WarpTheme::new(
        Fill::Solid(ColorU::from_u32(0xF5F4EFFF)),
        ColorU::from_u32(0x202722FF),
        Fill::Solid(ColorU::from_u32(0x087D50FF)),
        Some(Fill::Solid(ColorU::from_u32(0x066943FF))),
        Some(Details::Custom(details)),
        light_mode_colors(),
        None,
        Some("Coconut Light".to_string()),
    )
    .with_surfaces(Surfaces {
        sidebar: rgb(0xEEEFE9),
        editor: rgb(0xFBFAF6),
        panel: rgb(0xF0F0EA),
        elevated: rgb(0xFFFFFF),
        hover: rgb(0xE7E9E2),
        border: rgb(0xDCDDD5),
        selection: rgb(0xD9F2E5),
    })
    .with_text(TextColors {
        primary: rgb(0x202722),
        secondary: rgb(0x68756D),
        muted: rgb(0x929A92),
    })
    .with_syntax(SyntaxPalette {
        keyword: rgb(0x8157B9),
        function: rgb(0x087D50),
        string: rgb(0xA35C2E),
        number: rgb(0xA96516),
        variable: rgb(0x303B34),
        type_: rgb(0x277D68),
        comment: rgb(0x929A92),
        property: rgb(0x286EAD),
        tag: rgb(0xC43D37),
        punctuation: rgb(0x929A92),
    })
    .with_semantic(SemanticColors {
        success: rgb(0x087D50),
        warning: rgb(0xA96516),
        error: rgb(0xC43D37),
        info: rgb(0x286EAD),
        modified: rgb(0xA96516),
    })
}

/// Opaque colour from a `0xRRGGBB` literal.
fn rgb(hex: u32) -> ColorU {
    ColorU::from_u32((hex << 8) | 0xFF)
}
