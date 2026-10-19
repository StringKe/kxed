mod attributes;
mod document;
mod edits;
mod element;
mod embedded;
mod events;
mod forms;
mod grouping;
mod heading;
mod icons;
mod interactive;
mod list;
mod names;
mod phrasing;
mod sections;
mod tables;

#[cfg(test)]
mod tests;

pub use attributes::HtmlAttributes;
pub use document::{
    HtmlBase, HtmlBody, HtmlHead, HtmlHtml, HtmlLink, HtmlMeta, HtmlNoscript, HtmlScript, HtmlSlot,
    HtmlStyle, HtmlTemplate, HtmlTitle,
};
pub use edits::{HtmlDel, HtmlIns};
pub use element::{HtmlElement, ToHtml};
pub use embedded::{
    HtmlArea, HtmlAudio, HtmlCanvas, HtmlEmbed, HtmlIframe, HtmlImg, HtmlMap, HtmlObject,
    HtmlPicture, HtmlSource, HtmlTrack, HtmlVideo,
};
pub use events::{DomEvent, EventAction};
pub use forms::{
    HtmlButton, HtmlDatalist, HtmlFieldset, HtmlForm, HtmlInput, HtmlLabel, HtmlLegend, HtmlMeter,
    HtmlOptgroup, HtmlOption, HtmlOutput, HtmlProgress, HtmlSelect, HtmlTextarea,
};
pub use grouping::{HtmlBlockquote, HtmlDiv, HtmlFigcaption, HtmlFigure, HtmlHr, HtmlP, HtmlPre};
pub use heading::{HtmlH1, HtmlH2, HtmlH3, HtmlH4, HtmlH5, HtmlH6};
pub use icons::close_icon;
pub use interactive::{HtmlA, HtmlDetails, HtmlDialog, HtmlSummary};
pub use list::{HtmlDd, HtmlDl, HtmlDt, HtmlLi, HtmlMenu, HtmlOl, HtmlUl};
pub(crate) use names::validate_name;
pub use names::AttributeNameError;
pub use phrasing::{
    HtmlAbbr, HtmlB, HtmlBdi, HtmlBdo, HtmlBr, HtmlCite, HtmlCode, HtmlData, HtmlDfn, HtmlEm,
    HtmlI, HtmlKbd, HtmlMark, HtmlQ, HtmlRp, HtmlRt, HtmlRuby, HtmlS, HtmlSamp, HtmlSmall,
    HtmlSpan, HtmlStrong, HtmlSub, HtmlSup, HtmlTime, HtmlU, HtmlVar, HtmlWbr,
};
pub use sections::{
    HtmlAddress, HtmlArticle, HtmlAside, HtmlFooter, HtmlHeader, HtmlHgroup, HtmlMain, HtmlNav,
    HtmlSearch, HtmlSection,
};
pub use tables::{
    HtmlCaption, HtmlCol, HtmlColgroup, HtmlTable, HtmlTbody, HtmlTd, HtmlTfoot, HtmlTh, HtmlThead,
    HtmlTr,
};
