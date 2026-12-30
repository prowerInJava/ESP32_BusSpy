//! 中文字体。egui 自带字体没有 CJK 字形，缺了界面全是方块。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use egui::{Context, FontData, FontFamily, FontInsert, FontPriority, InsertFontFamily};

/// 优先单字体文件：集合字体（.ttc）只有第一张脸能被取到。
const CANDIDATES: &[&str] = &[
    r"C:\Windows\Fonts\simhei.ttf",
    r"C:\Windows\Fonts\Deng.ttf",
    r"C:\Windows\Fonts\msyh.ttf",
    r"C:\Windows\Fonts\msyh.ttc",
    r"C:\Windows\Fonts\simsun.ttc",
    "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
    "/System/Library/Fonts/PingFang.ttc",
    "/System/Library/Fonts/STHeiti Light.ttc",
];

/// 粗体单独注册一族：egui 的 `strong()` 只改文字颜色，不换字重。
const BOLD_CANDIDATES: &[&str] = &[
    r"C:\Windows\Fonts\msyhbd.ttc",
    r"C:\Windows\Fonts\Dengb.ttf",
    "/usr/share/fonts/opentype/noto/NotoSansCJK-Bold.ttc",
    "/usr/share/fonts/truetype/noto/NotoSansCJK-Bold.ttc",
];

const BOLD_FAMILY: &str = "busspy-bold";

static BOLD_READY: AtomicBool = AtomicBool::new(false);

fn pick(candidates: &[&str]) -> Option<PathBuf> {
    candidates
        .iter()
        .map(Path::new)
        .find(|path| path.is_file())
        .map(Path::to_path_buf)
}

pub fn install(ctx: &Context) -> bool {
    let installed = install_cjk(ctx);
    install_bold(ctx);
    installed
}

/// 真粗体字族；系统里没有粗体中文字体时返回 `None`，调用方退回常规字重。
pub fn bold_family() -> Option<FontFamily> {
    BOLD_READY
        .load(Ordering::Relaxed)
        .then(|| FontFamily::Name(BOLD_FAMILY.into()))
}

fn install_cjk(ctx: &Context) -> bool {
    let Some(path) = pick(CANDIDATES) else {
        return false;
    };
    let Ok(bytes) = std::fs::read(&path) else {
        return false;
    };
    // 只当兜底：拉丁字符继续用自带字体，列宽才不会跟着变。
    let families = [FontFamily::Proportional, FontFamily::Monospace]
        .into_iter()
        .map(|family| InsertFontFamily {
            family,
            priority: FontPriority::Lowest,
        })
        .collect();
    ctx.add_font(FontInsert::new(
        "cjk",
        FontData::from_owned(bytes),
        families,
    ));
    true
}

fn install_bold(ctx: &Context) {
    let Some(path) = pick(BOLD_CANDIDATES) else {
        return;
    };
    let Ok(bytes) = std::fs::read(&path) else {
        return;
    };
    ctx.add_font(FontInsert::new(
        "cjk-bold",
        FontData::from_owned(bytes),
        vec![InsertFontFamily {
            family: FontFamily::Name(BOLD_FAMILY.into()),
            priority: FontPriority::Highest,
        }],
    ));
    BOLD_READY.store(true, Ordering::Relaxed);
}
