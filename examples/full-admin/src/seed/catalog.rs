//! 演示店铺的分类与 40 件商品。价格单位是元，规格按「颜色 / 型号」写。

/// （分类名, 上级分类名）。上级为空的是一级分类。
pub const CATEGORIES: [(&str, &str); 14] = [
    ("手机配件", ""),
    ("手机壳", "手机配件"),
    ("充电器", "手机配件"),
    ("数据线", "手机配件"),
    ("音频设备", ""),
    ("耳机", "音频设备"),
    ("音箱", "音频设备"),
    ("电脑周边", ""),
    ("键盘", "电脑周边"),
    ("鼠标", "电脑周边"),
    ("支架", "电脑周边"),
    ("智能穿戴", ""),
    ("手环", "智能穿戴"),
    ("手表", "智能穿戴"),
];

pub struct ProductSeed {
    pub name: &'static str,
    pub category: &'static str,
    pub price: f64,
    pub specs: &'static [&'static str],
    pub tags: &'static str,
    pub material: &'static str,
}

const fn product(
    name: &'static str,
    category: &'static str,
    price: f64,
    specs: &'static [&'static str],
    tags: &'static str,
    material: &'static str,
) -> ProductSeed {
    ProductSeed {
        name,
        category,
        price,
        specs,
        tags,
        material,
    }
}

const COLORS: &[&str] = &["曜石黑", "云雾白", "远峰蓝"];
const TWO: &[&str] = &["黑色", "白色"];
const ONE: &[&str] = &["标准版"];
const LENGTHS: &[&str] = &["1 米", "2 米"];
const SIZES: &[&str] = &["S", "M", "L"];

pub const PRODUCTS: [ProductSeed; 40] = [
    product("磁吸透明手机壳", "手机壳", 59.0, COLORS, "热销,新品", "TPU"),
    product("液态硅胶手机壳", "手机壳", 49.0, COLORS, "热销", "硅胶"),
    product("碳纤维纹理手机壳", "手机壳", 89.0, TWO, "", "芳纶纤维"),
    product("防摔气囊手机壳", "手机壳", 39.0, TWO, "特价", "TPU"),
    product("皮革卡包手机壳", "手机壳", 129.0, TWO, "礼品", "头层牛皮"),
    product(
        "65W 氮化镓充电器",
        "充电器",
        149.0,
        TWO,
        "热销,快充",
        "PC 阻燃",
    ),
    product("20W 快充头", "充电器", 69.0, ONE, "快充", "PC 阻燃"),
    product(
        "三合一无线充电座",
        "充电器",
        299.0,
        TWO,
        "新品,礼品",
        "铝合金",
    ),
    product("车载快充", "充电器", 79.0, ONE, "", "铝合金"),
    product("10000mAh 充电宝", "充电器", 129.0, TWO, "热销", "PC"),
    product(
        "USB-C 编织数据线",
        "数据线",
        39.0,
        LENGTHS,
        "热销",
        "尼龙编织",
    ),
    product("Lightning 快充线", "数据线", 49.0, LENGTHS, "", "尼龙编织"),
    product("三合一伸缩数据线", "数据线", 59.0, ONE, "特价", "TPE"),
    product("240W 数据线", "数据线", 89.0, LENGTHS, "新品", "尼龙编织"),
    product("主动降噪蓝牙耳机", "耳机", 699.0, TWO, "热销,旗舰", "PC"),
    product("运动挂耳耳机", "耳机", 259.0, TWO, "运动", "硅胶"),
    product("头戴式监听耳机", "耳机", 899.0, ONE, "旗舰", "铝合金"),
    product("半入耳蓝牙耳机", "耳机", 199.0, TWO, "", "PC"),
    product("骨传导耳机", "耳机", 499.0, TWO, "新品,运动", "钛合金"),
    product("便携蓝牙音箱", "音箱", 199.0, COLORS, "热销", "织物"),
    product("桌面复古音箱", "音箱", 399.0, TWO, "礼品", "胡桃木"),
    product("户外防水音箱", "音箱", 329.0, TWO, "运动", "硅胶"),
    product("智能语音音箱", "音箱", 249.0, ONE, "", "织物"),
    product(
        "87 键机械键盘",
        "键盘",
        399.0,
        &["红轴", "茶轴", "青轴"],
        "热销",
        "PBT",
    ),
    product("无线静音键盘", "键盘", 199.0, TWO, "", "ABS"),
    product("便携折叠键盘", "键盘", 159.0, ONE, "特价", "铝合金"),
    product(
        "三模客制化键盘",
        "键盘",
        699.0,
        &["白轴", "冰淇淋轴"],
        "新品,旗舰",
        "铝合金",
    ),
    product("人体工学无线鼠标", "鼠标", 299.0, TWO, "热销", "ABS"),
    product("轻量化电竞鼠标", "鼠标", 349.0, TWO, "", "镁合金"),
    product("静音办公鼠标", "鼠标", 89.0, COLORS, "特价", "ABS"),
    product("触控板", "鼠标", 599.0, ONE, "旗舰", "玻璃"),
    product("铝合金笔记本支架", "支架", 129.0, TWO, "热销", "铝合金"),
    product("显示器增高架", "支架", 199.0, ONE, "", "胡桃木"),
    product("平板懒人支架", "支架", 69.0, TWO, "", "铝合金"),
    product("双屏显示器支架", "支架", 459.0, ONE, "新品", "钢"),
    product("运动手环 8", "手环", 249.0, COLORS, "热销,运动", "硅胶"),
    product("NFC 版手环", "手环", 299.0, TWO, "", "硅胶"),
    product(
        "儿童定位手表",
        "手表",
        399.0,
        &["粉色", "蓝色"],
        "礼品",
        "PC",
    ),
    product("户外运动手表", "手表", 1299.0, SIZES, "旗舰,运动", "钛合金"),
    product("智能商务手表", "手表", 999.0, TWO, "新品", "不锈钢"),
];

/// 客户姓名由姓与名组合，80 位客户各不相同。
pub const SURNAMES: [&str; 16] = [
    "王", "李", "张", "刘", "陈", "杨", "黄", "赵", "周", "吴", "徐", "孙", "马", "朱", "胡", "林",
];
pub const GIVEN: [&str; 20] = [
    "伟", "芳", "娜", "敏", "静", "磊", "洋", "艳", "勇", "杰", "娟", "涛", "明", "超", "霞", "平",
    "刚", "桂英", "子涵", "浩然",
];

pub const REGIONS: [&str; 10] = [
    "浙江/杭州",
    "浙江/宁波",
    "江苏/南京",
    "江苏/苏州",
    "广东/深圳",
    "广东/广州",
    "上海/上海",
    "北京/北京",
    "四川/成都",
    "湖北/武汉",
];

pub const STREETS: [&str; 6] = [
    "文三路 90 号",
    "科技园南区 6 栋",
    "人民路 188 号",
    "滨江大道 12 号",
    "中山北路 3 号",
    "建设东路 56 号",
];

/// 演示图片库：商品主图从这些图里选，`/media/products/<n>.svg` 由 `crate::media` 生成。
pub const IMAGES: u32 = 12;
