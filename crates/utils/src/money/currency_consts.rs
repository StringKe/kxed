//! 内置 ISO 4217 与稳定币关联常量及 `Currency::ALL` 全集。

use super::Currency;

impl Currency {
    pub const AED: Self = Self::from_const("AED");
    pub const AFN: Self = Self::from_const("AFN");
    pub const ALL_LEK: Self = Self::from_const("ALL");
    pub const AMD: Self = Self::from_const("AMD");
    pub const ANG: Self = Self::from_const("ANG");
    pub const AOA: Self = Self::from_const("AOA");
    pub const ARS: Self = Self::from_const("ARS");
    pub const AUD: Self = Self::from_const("AUD");
    pub const AWG: Self = Self::from_const("AWG");
    pub const AZN: Self = Self::from_const("AZN");
    pub const BAM: Self = Self::from_const("BAM");
    pub const BBD: Self = Self::from_const("BBD");
    pub const BDT: Self = Self::from_const("BDT");
    pub const BGN: Self = Self::from_const("BGN");
    pub const BHD: Self = Self::from_const("BHD");
    pub const BIF: Self = Self::from_const("BIF");
    pub const BMD: Self = Self::from_const("BMD");
    pub const BND: Self = Self::from_const("BND");
    pub const BOB: Self = Self::from_const("BOB");
    pub const BRL: Self = Self::from_const("BRL");
    pub const BSD: Self = Self::from_const("BSD");
    pub const BTN: Self = Self::from_const("BTN");
    pub const BWP: Self = Self::from_const("BWP");
    pub const BYN: Self = Self::from_const("BYN");
    pub const BZD: Self = Self::from_const("BZD");
    pub const CAD: Self = Self::from_const("CAD");
    pub const CDF: Self = Self::from_const("CDF");
    pub const CHF: Self = Self::from_const("CHF");
    pub const CLP: Self = Self::from_const("CLP");
    pub const CNY: Self = Self::from_const("CNY");
    pub const COP: Self = Self::from_const("COP");
    pub const CRC: Self = Self::from_const("CRC");
    pub const CUP: Self = Self::from_const("CUP");
    pub const CVE: Self = Self::from_const("CVE");
    pub const CZK: Self = Self::from_const("CZK");
    pub const DJF: Self = Self::from_const("DJF");
    pub const DKK: Self = Self::from_const("DKK");
    pub const DOP: Self = Self::from_const("DOP");
    pub const DZD: Self = Self::from_const("DZD");
    pub const EGP: Self = Self::from_const("EGP");
    pub const ERN: Self = Self::from_const("ERN");
    pub const ETB: Self = Self::from_const("ETB");
    pub const EUR: Self = Self::from_const("EUR");
    pub const FJD: Self = Self::from_const("FJD");
    pub const FKP: Self = Self::from_const("FKP");
    pub const GBP: Self = Self::from_const("GBP");
    pub const GEL: Self = Self::from_const("GEL");
    pub const GHS: Self = Self::from_const("GHS");
    pub const GIP: Self = Self::from_const("GIP");
    pub const GMD: Self = Self::from_const("GMD");
    pub const GNF: Self = Self::from_const("GNF");
    pub const GTQ: Self = Self::from_const("GTQ");
    pub const GYD: Self = Self::from_const("GYD");
    pub const HKD: Self = Self::from_const("HKD");
    pub const HNL: Self = Self::from_const("HNL");
    pub const HTG: Self = Self::from_const("HTG");
    pub const HUF: Self = Self::from_const("HUF");
    pub const IDR: Self = Self::from_const("IDR");
    pub const ILS: Self = Self::from_const("ILS");
    pub const INR: Self = Self::from_const("INR");
    pub const IQD: Self = Self::from_const("IQD");
    pub const IRR: Self = Self::from_const("IRR");
    pub const ISK: Self = Self::from_const("ISK");
    pub const JMD: Self = Self::from_const("JMD");
    pub const JOD: Self = Self::from_const("JOD");
    pub const JPY: Self = Self::from_const("JPY");
    pub const KES: Self = Self::from_const("KES");
    pub const KGS: Self = Self::from_const("KGS");
    pub const KHR: Self = Self::from_const("KHR");
    pub const KMF: Self = Self::from_const("KMF");
    pub const KPW: Self = Self::from_const("KPW");
    pub const KRW: Self = Self::from_const("KRW");
    pub const KWD: Self = Self::from_const("KWD");
    pub const KYD: Self = Self::from_const("KYD");
    pub const KZT: Self = Self::from_const("KZT");
    pub const LAK: Self = Self::from_const("LAK");
    pub const LBP: Self = Self::from_const("LBP");
    pub const LKR: Self = Self::from_const("LKR");
    pub const LRD: Self = Self::from_const("LRD");
    pub const LSL: Self = Self::from_const("LSL");
    pub const LYD: Self = Self::from_const("LYD");
    pub const MAD: Self = Self::from_const("MAD");
    pub const MDL: Self = Self::from_const("MDL");
    pub const MGA: Self = Self::from_const("MGA");
    pub const MKD: Self = Self::from_const("MKD");
    pub const MMK: Self = Self::from_const("MMK");
    pub const MNT: Self = Self::from_const("MNT");
    pub const MOP: Self = Self::from_const("MOP");
    pub const MRU: Self = Self::from_const("MRU");
    pub const MUR: Self = Self::from_const("MUR");
    pub const MVR: Self = Self::from_const("MVR");
    pub const MWK: Self = Self::from_const("MWK");
    pub const MXN: Self = Self::from_const("MXN");
    pub const MYR: Self = Self::from_const("MYR");
    pub const MZN: Self = Self::from_const("MZN");
    pub const NAD: Self = Self::from_const("NAD");
    pub const NGN: Self = Self::from_const("NGN");
    pub const NIO: Self = Self::from_const("NIO");
    pub const NOK: Self = Self::from_const("NOK");
    pub const NPR: Self = Self::from_const("NPR");
    pub const NZD: Self = Self::from_const("NZD");
    pub const OMR: Self = Self::from_const("OMR");
    pub const PAB: Self = Self::from_const("PAB");
    pub const PEN: Self = Self::from_const("PEN");
    pub const PGK: Self = Self::from_const("PGK");
    pub const PHP: Self = Self::from_const("PHP");
    pub const PKR: Self = Self::from_const("PKR");
    pub const PLN: Self = Self::from_const("PLN");
    pub const PYG: Self = Self::from_const("PYG");
    pub const QAR: Self = Self::from_const("QAR");
    pub const RON: Self = Self::from_const("RON");
    pub const RSD: Self = Self::from_const("RSD");
    pub const RUB: Self = Self::from_const("RUB");
    pub const RWF: Self = Self::from_const("RWF");
    pub const SAR: Self = Self::from_const("SAR");
    pub const SBD: Self = Self::from_const("SBD");
    pub const SCR: Self = Self::from_const("SCR");
    pub const SDG: Self = Self::from_const("SDG");
    pub const SEK: Self = Self::from_const("SEK");
    pub const SGD: Self = Self::from_const("SGD");
    pub const SHP: Self = Self::from_const("SHP");
    pub const SLE: Self = Self::from_const("SLE");
    pub const SOS: Self = Self::from_const("SOS");
    pub const SRD: Self = Self::from_const("SRD");
    pub const SSP: Self = Self::from_const("SSP");
    pub const STN: Self = Self::from_const("STN");
    pub const SYP: Self = Self::from_const("SYP");
    pub const SZL: Self = Self::from_const("SZL");
    pub const THB: Self = Self::from_const("THB");
    pub const TJS: Self = Self::from_const("TJS");
    pub const TMT: Self = Self::from_const("TMT");
    pub const TND: Self = Self::from_const("TND");
    pub const TOP: Self = Self::from_const("TOP");
    pub const TRY: Self = Self::from_const("TRY");
    pub const TTD: Self = Self::from_const("TTD");
    pub const TWD: Self = Self::from_const("TWD");
    pub const TZS: Self = Self::from_const("TZS");
    pub const UAH: Self = Self::from_const("UAH");
    pub const UGX: Self = Self::from_const("UGX");
    pub const USD: Self = Self::from_const("USD");
    pub const USDC: Self = Self::from_const("USDC");
    pub const USDT: Self = Self::from_const("USDT");
    pub const UYU: Self = Self::from_const("UYU");
    pub const UZS: Self = Self::from_const("UZS");
    pub const VED: Self = Self::from_const("VED");
    pub const VES: Self = Self::from_const("VES");
    pub const VND: Self = Self::from_const("VND");
    pub const VUV: Self = Self::from_const("VUV");
    pub const WST: Self = Self::from_const("WST");
    pub const XAF: Self = Self::from_const("XAF");
    pub const XCD: Self = Self::from_const("XCD");
    pub const XCG: Self = Self::from_const("XCG");
    pub const XOF: Self = Self::from_const("XOF");
    pub const XPF: Self = Self::from_const("XPF");
    pub const YER: Self = Self::from_const("YER");
    pub const ZAR: Self = Self::from_const("ZAR");
    pub const ZMW: Self = Self::from_const("ZMW");
    pub const ZWG: Self = Self::from_const("ZWG");
    pub const ZWL: Self = Self::from_const("ZWL");

    /// 全部内置标准币种（ISO 4217 活跃币种 + `USDC`/`USDT`）。
    pub const ALL: [Currency; 159] = [
        Self::AED, Self::AFN, Self::ALL_LEK, Self::AMD, Self::ANG, Self::AOA, Self::ARS, Self::AUD,
        Self::AWG, Self::AZN, Self::BAM, Self::BBD, Self::BDT, Self::BGN, Self::BHD, Self::BIF,
        Self::BMD, Self::BND, Self::BOB, Self::BRL, Self::BSD, Self::BTN, Self::BWP, Self::BYN,
        Self::BZD, Self::CAD, Self::CDF, Self::CHF, Self::CLP, Self::CNY, Self::COP, Self::CRC,
        Self::CUP, Self::CVE, Self::CZK, Self::DJF, Self::DKK, Self::DOP, Self::DZD, Self::EGP,
        Self::ERN, Self::ETB, Self::EUR, Self::FJD, Self::FKP, Self::GBP, Self::GEL, Self::GHS,
        Self::GIP, Self::GMD, Self::GNF, Self::GTQ, Self::GYD, Self::HKD, Self::HNL, Self::HTG,
        Self::HUF, Self::IDR, Self::ILS, Self::INR, Self::IQD, Self::IRR, Self::ISK, Self::JMD,
        Self::JOD, Self::JPY, Self::KES, Self::KGS, Self::KHR, Self::KMF, Self::KPW, Self::KRW,
        Self::KWD, Self::KYD, Self::KZT, Self::LAK, Self::LBP, Self::LKR, Self::LRD, Self::LSL,
        Self::LYD, Self::MAD, Self::MDL, Self::MGA, Self::MKD, Self::MMK, Self::MNT, Self::MOP,
        Self::MRU, Self::MUR, Self::MVR, Self::MWK, Self::MXN, Self::MYR, Self::MZN, Self::NAD,
        Self::NGN, Self::NIO, Self::NOK, Self::NPR, Self::NZD, Self::OMR, Self::PAB, Self::PEN,
        Self::PGK, Self::PHP, Self::PKR, Self::PLN, Self::PYG, Self::QAR, Self::RON, Self::RSD,
        Self::RUB, Self::RWF, Self::SAR, Self::SBD, Self::SCR, Self::SDG, Self::SEK, Self::SGD,
        Self::SHP, Self::SLE, Self::SOS, Self::SRD, Self::SSP, Self::STN, Self::SYP, Self::SZL,
        Self::THB, Self::TJS, Self::TMT, Self::TND, Self::TOP, Self::TRY, Self::TTD, Self::TWD,
        Self::TZS, Self::UAH, Self::UGX, Self::USD, Self::USDC, Self::USDT, Self::UYU, Self::UZS,
        Self::VED, Self::VES, Self::VND, Self::VUV, Self::WST, Self::XAF, Self::XCD, Self::XCG,
        Self::XOF, Self::XPF, Self::YER, Self::ZAR, Self::ZMW, Self::ZWG, Self::ZWL,
    ];
}
