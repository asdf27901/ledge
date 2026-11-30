# Ledge 二次元展示台 · 自定义角色接入文档

Ledge 的顶部灵动岛内置了一个 **60fps 个人二次元展示台**。内置示例角色包可以随时在独立配置窗口的 **「展示台与角色」** 中一键隐藏或自定义改名；你也可以通过**角色包目录**自由接入任何你喜欢的二次元角色，并且每个角色都有独立开关、可重命名、可自由同台混搭。

---

## 1. 角色包放置目录

在 Ledge 独立配置窗口（点击顶岛「设置」或右键托盘「偏好设置」）进入 **「展示台与角色」**，点击 **「角色目录」** 即可直接打开本机角色目录（默认路径）：

```text
%LOCALAPPDATA%\Ledge\Ledge\data\characters\
```

放好素材后，点击 **「重新扫描」**，新角色会立刻出现在自定义角色列表中并实时同步到顶岛，开启开关即可登台。

---

## 2. 极简接入（零 JSON 配置，10 秒上手）

如果你手头已经有透明背景的 **GIF / WebP / PNG** 图片，直接把文件丢进 `characters/` 目录即可，**不需要写任何配置文件**：

```text
characters/
├── frieren.gif      ← 透明动图，直接循环播放
└── rem.png          ← 透明静态 Q 版图，自动获得跳跃、后空翻、挥手、张望、冲刺急刹等动作
```

- 文件名自动作为角色名称（也可在设置窗口直接点击名称改名）；
- 单个素材建议控制在 **10 MB 以内**，透明 PNG 推荐分辨率 **`384×384` ~ `512×512`**（高分屏 3×~4× 超采样渲染极清晰）。

---

## 3. 动作流派（`archetype` / `style`）与原著专属动作引擎

Ledge 展示台支持按角色职业流派自动区分动作库，**剑士角色绝不出现魔法阵，不同角色拥有贴合原著的专属招牌动作**：

| 字段配置 | 适用角色 | 解锁专属动作 |
|---|---|---|
| `"style": "sylphy"` | 希露菲 / 菲兹风格（无咏唱风与治愈） | 风翼轻盈浮空滑行 · 高阶无声治愈柔光 · 菲兹无声风结界 · 无咏唱疾风刃 |
| `"style": "roxy"` | 洛琪希风格（正统水圣级法师） | **水圣级·豪雷积层云（雷雨+闪电劈落）** · 水王级冰柱连射 · 缩短咏唱水魔法阵 · 天然呆扶帽发呆 `…` |
| `"style": "rudeus"` | 卢迪乌斯风格（无咏唱岩炮弹/泥沼） | **无咏唱超高速岩炮弹（配音爆环）** · 招牌泥沼地面翻涌 · 预知魔眼闪动+预判闪避 · 土魔术岩柱弹跳 |
| `"style": "eris"` / `"archetype": "sword"` | 艾莉丝 / 剑士风格（纯剑技，零魔法阵） | **剑神流奥义·光之太刀（突破音障一闪）** · 狂犬凶猛三连斩+十字斩 · 剑王红莲斗气爆发 · 狂犬跺脚傲娇 `💢` |
| `"archetype": "mage"` | 通用法师角色 | 正统水魔法阵 · 轻盈浮空 · 冰柱/元素弹幕 |
| `"archetype": "general"` | 日常 / 通用角色（默认） | 7 种通用动作（元气跑 / 疾跑 / 连跳 / 挥手 / 张望 / 急刹滑步 / 蹲坐小憩） |

> 若省略 `style` 与 `archetype`：当 `signatureFx` 为 `"slash"` 时自动识别为剑士，为 `"wind" | "water" | "mana"` 时自动识别为法师，其余默认为通用角色。

---

## 4. 进阶接入：完整角色包（`character.json`）

在 `characters/` 下为每个角色新建一个子文件夹，放入 `character.json` 和对应图片素材：

```text
characters/
└── frieren/
    ├── character.json
    ├── upper.png
    └── full.png
```

Ledge 支持 **3 种专业渲染模式**：

---

### 模式 A：`puppet`（高清剪纸骨骼模式 · 最推荐）

提供「去掉双腿的透明上半身 `upper.png`」和「完整站姿 `full.png`」（两张图尺寸和头部位置对齐），Ledge 会用 60fps 骨骼引擎自动赋予该角色对应流派的全套随机动作。

> **提示**：如果你只有一张完整的透明图、不想手动擦掉腿，也可以只填 `fullImage`（省略 `upperImage`），展示台会自动切到「整体弹性骨骼」模式，同样完整支持 16 种动作与对应流派特效！

#### 示例 1：法师角色（`archetype: "mage"`）

```json
{
  "id": "frieren",
  "name": "芙莉莲",
  "kind": "puppet",
  "archetype": "mage",
  "upperImage": "upper.png",
  "fullImage": "full.png",
  "hipX": 0.54,
  "hipY": 0.72,
  "legColor": "#fde4d2",
  "farLegColor": "#e2bfa8",
  "bootColor": "#5b4636",
  "farBootColor": "#3e2f24",
  "auraColor": "#60a5fa",
  "signatureFx": "mana"
}
```

#### 示例 2：剑士角色（`archetype: "sword"`）

```json
{
  "id": "saber-knight",
  "name": "赤红剑士",
  "kind": "puppet",
  "archetype": "sword",
  "upperImage": "upper.png",
  "fullImage": "full.png",
  "hipX": 0.55,
  "hipY": 0.68,
  "legColor": "#fde2cc",
  "farLegColor": "#e0ba9e",
  "bootColor": "#5d3a24",
  "farBootColor": "#432919",
  "auraColor": "#ef4444",
  "signatureFx": "slash"
}
```

#### 字段说明

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `id` | string | 否 | 唯一 ID（省略时自动用文件夹名） |
| `name` | string | 否 | 默认角色名（仍可在设置页随时自定义改名） |
| `kind` | string | 是 | 固定填 `"puppet"` |
| `archetype` | string | 否 | 动作流派：`"mage"`（法师）/ `"sword"`（剑士）/ `"general"`（通用） |
| `upperImage` | string | 否 | 相对路径，去掉双腿的透明上半身 PNG（面朝右） |
| `fullImage` | string | 是 | 相对路径，完整透明站姿 PNG（面朝右） |
| `hipX` | number | 否 | 髋关节水平比例 `0.0 ~ 1.0`（默认 `0.54`） |
| `hipY` | number | 否 | 髋关节垂直比例 `0.0 ~ 1.0`（默认 `0.72`） |
| `legColor` / `farLegColor` | string | 否 | 前腿 / 后腿（稍暗体现景深）配色，支持肤色或裤袜色 |
| `bootColor` / `farBootColor` | string | 否 | 前靴 / 后靴配色 |
| `auraColor` | string | 否 | 角色专属特效主色（Hex，如 `#60a5fa` / `#ef4444`） |
| `signatureFx` | string | 否 | 特效视觉风格：`"wind"`（风环）/ `"water"`（水纹）/ `"mana"`（魔法阵）/ `"slash"`（剑气斩击）/ `"sparkle"`（星芒）/ `"none"` |

---

### 模式 B：`spritesheet`（帧动画精灵表模式）

如果你自己画了或导出了 Spine / Live2D / Aseprite 的多动作透明帧表 PNG，可直接按行映射不同状态：

```json
{
  "id": "miku-sheet",
  "name": "初音未来",
  "kind": "spritesheet",
  "archetype": "general",
  "sheetImage": "sheet.png",
  "frameWidth": 256,
  "frameHeight": 256,
  "fps": 12,
  "auraColor": "#2dd4bf",
  "signatureFx": "sparkle",
  "spriteStates": {
    "run":  { "row": 0, "frames": 6, "fps": 12 },
    "idle": { "row": 1, "frames": 4, "fps": 8 },
    "jump": { "row": 2, "frames": 4, "fps": 10 },
    "cast": { "row": 3, "frames": 4, "fps": 10 }
  }
}
```

- `spriteStates` 支持 `run`、`idle`、`jump`、`cast` 四个槽位，未提供的状态会自动回退到 `run` 或第一行。

---

### 模式 C：`animated`（多状态透明 GIF / WebP 动图包）

适合从动画、表情包或 Live2D 导出透明 GIF / WebP 动图：

```json
{
  "id": "bocchi",
  "name": "后藤一里",
  "kind": "animated",
  "archetype": "general",
  "auraColor": "#f472b6",
  "signatureFx": "sparkle",
  "states": {
    "default": "run.gif",
    "idle": "idle.gif",
    "jump": "jump.gif",
    "cast": "cast.gif"
  }
}
```

---

## 5. 素材清晰度与制作建议

1. **推荐分辨率**：`360×440` ~ `512×512` 透明底 PNG（Ledge 展示台使用 3×~4× 超采样渲染，高清线稿在 2K/4K 屏上会非常锐利）。
2. **朝向统一**：默认建议**面朝右侧**，这样开启「自由巡游」向左折返或转身时会自动水平镜像，方向始终自然。
3. **抠图与白发防溢色**：如果用 AI 生成白发角色，建议生成时用**纯品红 `#FF00FF`** 或纯蓝背景再扣透明通道，避免白底抠图把白发边缘啃掉。
4. **动作微调**：如果骨骼腿部位置稍微偏上/偏下，调 `hipY`（增大往下移，减小往上移），改完点击设置窗口的「重新扫描」即可热更新预览，无需重启 Ledge。
