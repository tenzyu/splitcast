pub const MAX_SECONDS: u64 = 600;
pub const MAX_PRODUCT_SECONDS: u64 = 3600;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Profile { Diagnostic, Product }
impl Profile {
    pub fn max_seconds(self) -> u64 {
        match self { Self::Diagnostic => MAX_SECONDS, Self::Product => MAX_PRODUCT_SECONDS }
    }
    pub fn detailed(self) -> bool { self == Self::Diagnostic }
    pub fn name(self) -> &'static str {
        match self { Self::Diagnostic => "diagnostic", Self::Product => "product-summary" }
    }
}
