# Anchor · Rust 运行时

MIT。运行 `cargo test --locked`，使用 `cargo build --release --locked` 构建命令行和库。

## Rust

在本仓库中运行下列命令，将示例文件路径替换为自己的工程或烘焙文件。

```powershell
cargo run --release --locked -- samples/lamp.anchor.json --list
cargo run --release --locked -- samples/lamp.anchor.json frame.png 24
cargo run --release --locked -- samples/lamp.motion.json loop.gif
cargo run --release --locked -- samples/lamp.anchor.json crop.png 12.5 --size 640x480 --center 15,0 --height 460
```

第三个位置参数是帧号，第四个是套装名。--clip 指定工程片段，默认使用保存时的活动片段。未知套装在未定义它的层上沿用当前贴图。CLI 默认取景中心为原点、高度 512 个单位，PNG 默认输出 1024 方图，GIF 默认 512 方图。CLI 不自动套用编辑器的导出范围或音频设置。GIF 按累计时长分配百分之一秒的帧间隔，超过 100 fps 会拒绝。

将仓库作为 Cargo path 依赖，包名 `anchor-runtime`。Project::load 解析工程，Player::load 解析烘焙动作。下面的代码演示独立播放时钟。可让多个实例借用同一个只读动画。

```rust
use anchor_runtime::{Playback, Project, render_draws};

fn update(bytes: &[u8]) -> Result<(), String> {
    let project = Project::load(bytes)?;
    let mut clock = Playback::new(&project);
    for event in clock.play(true).events { println!("{event}"); }
    let tick = clock.tick(1.0 / 60.0)?;
    for name in tick.events {
        println!("{name}");
    }
    let draws = clock.sample(None);
    let _pixels = render_draws(draws, 640, 480, 1.0, [0.0, 0.0])?;
    Ok(())
}
```

实际游戏中在加载时建立工程和时钟，每次更新仅调用 tick 和 sample。Draw 提供顶点、UV、三角形、贴图和透明度，宿主可以用自己的 GPU 渲染。Project 另有 clips、select_clip 和 anchors。项目自定义插件无法由 Rust 直接执行，遇到启用的未知效果将返回错误，可先通过编辑器烘焙。

## 独立控制多片段工程

```rust
use anchor_runtime::{Mixer, Project};

fn start(bytes: &[u8]) -> Result<Mixer, String> {
    let mut actor = Mixer::new(Project::load(bytes)?);
    for event in actor.play_clip("idle", 0.0)?.events { println!("{event}"); }
    actor.tick(0.5)?;
    for event in actor.play_clip("run", 0.25)?.events { println!("{event}"); }
    actor.tick(1.0 / 60.0)?;
    let _draws = actor.sample(None);
    Ok(actor)
}
```

把 Mixer 保存在角色实例中。每帧用 tick 推进秒数并处理返回的事件，sample 返回绘制数据。pause、resume、seek 分别暂停、继续、按帧定位。speed 为负时倒放，looping=false 时保留终态。未知名称返回错误，当前动作不受影响。

## 事件语义

正向重播或切换片段立即交付一次第 0 帧事件。继续播放和直接 seek 不触发事件。正向推进在 (旧帧, 新帧] 触发，倒放在 [新帧, 旧帧) 触发。跨多圈时按照经过顺序投递，循环边界正向先终点后起点，反向先起点后终点。Rust 的 tick 在暂停时不推进。单次跨过 65,536 个以上循环标记会拒绝该次推进，可以改为 seek 或将步长拆小。

非循环时动作包在末尾保留最后一个可见帧，工程可以采到作者在终点写入的额外姿势。相同整数帧的顶点对照与透明度验证方法见编辑器仓库 docs/QA.md。

## 挂点与控制

`Mixer` 在切换后的姿势上施加工程空间目标。名称必须唯一。权重范围 0 到 1，释放后恢复动画。绝对锁定和固定点拒绝直接控制。姿势受关节约束，目标超出可达范围时以实际挂点为准。

```rust
mixer.set_target("左腕", [20., 50.], 0.75)?;
let [x, y, radians] = mixer.marker("左腕", Some("左肘"), [4., 0.])?;
mixer.release_target("左腕")?;
mixer.set_texture("左鞋", Some(image::open("shoe.png").map_err(|e| e.to_string())?.to_rgba8()))?;
let draws = mixer.sample(None);
mixer.set_texture("左鞋", None)?;
```

`Project::marker(time, name)` 按上游到当前点的方向返回变换。烘焙包可用 `Player::marker(frame, name)` 读取可选逐帧值。绘制指令已按当前帧的顺序排列。烘焙动作无法重新解算锚点。

## 周期相位

`normalized_phase()` 返回当前帧除以片段长度。`seek_phase(phase)` 按归一化位置静默跳转，循环时取模，单次播放时限制在 0 到 1。`play_synced(name, seconds)` 在目标片段的对应相位开始混合，不重新触发第 0 帧事件。普通起播沿用 `play_clip`。支撑期不同的步态可由游戏再调用 `seek_phase` 对齐脚步。

## 创作自动化

原有列举、渲染和播放功能仍可独立运行。新增创作命令复用编辑器的 GDScript 逻辑。设置 GODOT 为 Godot 4.8 可执行文件，ANCHOR_EDITOR 为同步好插件的 anchor-editor 根目录。图片需要图形环境。使用 anchor-runtime --help 查看入口，完整参数和会话权限见 anchor-editor/skills/anchor/commands.md。

从本目录运行 `python -m pip install ./python` 安装外部 SDK，将 release 版 anchor-runtime 放入 PATH 或设置 ANCHOR_CLI。以下两个脚本调用示例会生成新工程，目标文件必须不存在。

```sh
python python/examples/procedural.py ../anchor-orbit/art/Orbit.anchor.json breathing.anchor.json
python python/examples/procedural.py ../anchor-editor/examples/gallery/spider.anchor.json stride.anchor.json --spider
```

Project(path) 读取磁盘文件并保留版本，调用 derive、keyframe、order 将操作暂存在 ops 中。apply(dry_run=True) 预演，save_as(path) 生成新副本。connect(directory) 连接指定本地会话。会话写入需显式启用，先预演再调用 apply()，可通过 undo() 恢复。AnchorError.index 表示批次内的错误位置。

## 局部动作

通过 Mixer::set_overlays 传入 Vec<Overlay>。例如用 serde_json 从 `[{"clip":"combat","pins":[12,13],"layers":[5],"weight":0.6,"frame":8}]` 反序列化，以空列表移除。索引仅适用于 Orbit Cat 示例，按工程调整。Mixer.smooth_fade 可切换平滑过渡。详见 anchor-spec/PLAYBACK.md。

在 anchor-orbit 运行 tests/overlays.gd 并在 -- 后传绝对输出文件名，再从本仓库运行 `cargo run --locked --release --example compare_overlays -- ../anchor-orbit/art/Orbit.anchor.json samples.json`，将 samples.json 替换为输出路径。
