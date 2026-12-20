window.HUD_GUIDES = {
  en: [
    {
      id: 'connect',
      title: 'Connect to Ollama',
      description: 'Make your first local request and verify that the dashboard is reading your machine.',
      steps: [
        'Start the Ollama desktop app or run ollama serve if no Ollama service is running. Pull a model you can run locally.',
        'Start the installed Rust HUD and open the address it prints. Choose an installed model in Test Flight, or generate a response in a separate terminal with ollama run.',
        'If Ollama is offline in the HUD, check /api/version on the Ollama host. Pass --ollama HOST:PORT if your server uses a different address.'
      ],
      command: 'ollama pull qwen3:0.6b\nollama-hud --open',
      links: [
        { label: 'Ollama downloads', url: 'https://ollama.com/download' },
        { label: 'Troubleshooting Ollama', url: 'https://docs.ollama.com/troubleshooting' }
      ]
    },
    {
      id: 'signals',
      title: 'Read a live run',
      description: 'Identify where time goes before changing the model, context size or hardware settings.',
      steps: [
        'Load time measures model initialization. Prefill throughput measures prompt processing. Decode throughput measures generated tokens per second.',
        'Time to first token (TTFT) includes the wait until the first streamed output. In Test Flight, that output may be thinking text.',
        'For requests from other clients, detailed phases and timings depend on accessible runner data or logs. A dash means that a measurement is unavailable.'
      ],
      links: [
        { label: 'Ollama Generate API and timing fields', url: 'https://docs.ollama.com/api/generate' },
        { label: 'Where Ollama writes logs', url: 'https://docs.ollama.com/troubleshooting' }
      ]
    },
    {
      id: 'benchmark',
      title: 'Benchmark consistently',
      description: 'Compare two runs under the same inputs and runtime conditions.',
      steps: [
        'Fix the model tag, prompt, context size, output cap and thinking setting. Keep the Ollama version and hardware the same unless one is the variable you are testing.',
        'Measure cold starts separately. Cold mode requests a model unload before each run, so use an idle server where unloading will not interrupt another client.',
        'Repeat warm runs and compare median decode throughput (P50) and mean TTFT. Use more repetitions for P95 decode throughput and keep reports with their settings.'
      ],
      command: 'ollama-hud bench --model qwen3:0.6b --presets sprint --repeat 5 --ctx 4096 --max-tokens 128 --think off --json report.json --csv report.csv',
      links: [
        { label: 'Ollama model residency and keep_alive', url: 'https://docs.ollama.com/faq#how-do-i-keep-a-model-loaded-in-memory-or-make-it-unload-immediately' }
      ]
    },
    {
      id: 'batch',
      title: 'Reuse long prompts',
      description: 'Use the live Rust HUD for independent questions about the same documents.',
      steps: [
        'In Bench Lab, select the model and enough context. Turn off Cold start and choose Preload to load the model while you prepare the prompts. The 10-minute idle timer can change on the next request.',
        'Open Batch inference and select Shared text. For your own questions, put each complete prompt between separator lines containing only ---. Put common material first and the question last.',
        'Set a seed and run the batch. The HUD groups similar openings and shows each answer in its original position. Save results to keep the answers and timings.',
        'Compare against Input order from the same starting cache state. A runner that already holds all documents may see little improvement. Check the answers separately.'
      ],
      command: 'ollama-hud batch --model qwen3:0.6b --input prompts.json --seed 42',
      links: [
        { label: 'Generate API and cache counters', url: 'https://docs.ollama.com/api/generate' }
      ]
    },
    {
      id: 'drafts',
      title: 'Test speculative decoding',
      description: 'For edits that retain most of the input, a compatible runner can propose matching runs of tokens and verify them in groups. Free-form generation may be slower.',
      steps: [
        'Start a separate engine with the command below. The setting applies only to its local Ollama process. Keep only one runner active for unambiguous telemetry.',
        'Select Local edit in Test Flight and run it. Check Layer & cache allocation for ngram-simple. Its last-reported counts are only a runner observation. Select Drafts in the flight log to inspect a specific request.',
        'In Research Lab, open HUD telemetry for task IDs, ports, slots, attribution and per-request draft counters. Parallel requests can make attribution ambiguous. A missing report cannot establish zero proposals.',
        'Acceptance is accepted tokens divided by proposed tokens. Rejection uses rejected tokens over the same denominator. Both are N/A for zero proposals. Contribution uses final output tokens as the denominator and requires independent proof of inclusion.'
      ],
      command: 'ollama-hud launch --speculative --open',
      links: []
    },
    {
      id: 'research',
      title: 'Run a speculation A/B test',
      description: 'Research Lab compares actual elapsed time with N-gram speculation off and on. Published measurements are clearly labeled. Replay cannot launch new experiments.',
      steps: [
        'Open Research Lab with Alt + L. In the live Rust HUD, choose New experiment and the Speculative A/B template. Start with one local model, JSON editing, one context length and six repetitions. For a full copy, try the 512-token formatting control.',
        'Review the synthetic prompts, memory and time limits. Keep the machine idle and start the experiment. The HUD runs each arm in isolation, warms it up and checks the observed runner settings. You can pause or cancel the queue.',
        'In Speculation, filter by model and workload. Each point represents a verified pair. Its x value is measured acceptance. Its y value is baseline wall time divided by speculative wall time. Values above 1× are faster. Zero proposals have their own rows.',
        'Hover or use the arrow keys to inspect points, then click or press Enter to review both requests. The selector inside a pair lets you inspect overlapping points. Check output length, cache reuse and correctness. Export the plot as SVG or PNG.',
        'In Experiments, select a saved experiment and export the complete JSON, request CSV, standalone HTML or reusable configuration. The command below expects the exported experiment.json and the same installed models.',
        'Check 2–6 completed experiments on the same hardware and backend, then choose Compare selected. This read-only view pools matching groups. In Regression, choose a baseline and candidate. Compare again after changes before saving the comparison JSON or CSV.'
      ],
      command: 'ollama-hud lab --config experiment.json',
      links: []
    },
    {
      id: 'parallel',
      title: 'Tune batch throughput',
      description: 'Use the live Rust HUD to compare parallel requests. A higher batch rate can still mean a longer wait for the first token.',
      steps: [
        'Choose a model, context and thinking mode. When the server is idle, select Calibrate parallelism. One warmup and 24 short synthetic requests test 1, 2 and 4 concurrent requests twice. Calibration sends none of your prompts.',
        'Review throughput and median time to first token, then apply the recommendation if it suits your workload. Parallel execution needs Ollama support and more memory. Changing the model, context or thinking mode clears the recommendation.',
        'Run your own batch twice, first with one request at a time and then with the recommended setting. Keep prompts, seed, model and generation settings fixed. Compare total time and identical answers. Cache state and sampling can affect both.',
        'For repeated prompts, enter a seed and opt in to reuse one answer per exact match within this batch. The HUD counts generated tokens once and divides by total batch time. The result download contains answers, so review it before sharing.'
      ],
      links: []
    },
    {
      id: 'memory',
      title: 'Diagnose memory pressure',
      description: 'Check the allocated context and CPU/GPU split when a longer prompt slows a run down.',
      steps: [
        'Run ollama ps while the model is loaded. Read PROCESSOR and CONTEXT if your Ollama version reports them, and compare with the HUD’s memory and offload readings.',
        'Keep the prompt and output cap fixed while lowering the requested context in Test Flight. Allow enough room for all input tokens and the expected response.',
        'If the model still spills onto the CPU or the system starts paging, repeat with a smaller local model or a lower-bit quantization that meets your quality needs.'
      ],
      command: 'ollama ps',
      links: [
        { label: 'Ollama context length and offloading', url: 'https://docs.ollama.com/context-length' },
        { label: 'Ollama hardware support', url: 'https://docs.ollama.com/gpu' }
      ]
    },
    {
      id: 'thinking',
      title: 'Observe thinking and tool calls',
      description: 'Measure current reasoning and tool-enabled workflows with explicit model settings.',
      steps: [
        'Check your model’s capabilities with /api/show. On supported Ollama versions, thinking.values lists the boolean controls or named levels the model accepts.',
        'Compare the same prompt using the model default and any supported override. Time to first streamed output can differ from time to first answer text.',
        'For tool calls, send requests from a client using Ollama’s Chat API with tools, then watch available local telemetry in the HUD. Test Flight runs text generation.'
      ],
      links: [
        { label: 'Ollama thinking controls', url: 'https://docs.ollama.com/capabilities/thinking' },
        { label: 'Ollama tool calling', url: 'https://docs.ollama.com/capabilities/tool-calling' }
      ]
    },
    {
      id: 'record',
      title: 'Record and replay telemetry',
      description: 'Capture a performance issue for review on another machine without the original model or GPU.',
      steps: [
        'Start recording in the Rust Web HUD, reproduce the issue, then stop and download the JSON. Keep the tested model tag and runtime settings with the recording.',
        'Inspect the capture with replay-info or open it in replay mode. The bundled demo is also a recording and represents the machine it was captured on.',
        'Select Peak to pause on the fastest sampled decode frame. Drag to seek or use the arrow keys. Playback changes apply to everyone watching that Rust server.',
        'Use Compare benchmarks in Test Flight to compare two saved runs. Inspect prompt lengths, settings and sensor coverage before interpreting differences.',
        'Review files before sharing. Export masks usernames in common home directory paths. Recordings can still reveal hardware, model names and telemetry.'
      ],
      command: 'ollama-hud replay-info capture.json\nollama-hud --open --replay capture.json --replay-speed 0.5',
      links: []
    },
    {
      id: 'monitor',
      title: 'Monitor from a phone or Prometheus',
      description: 'Use the Rust engine for local metrics or a second screen on a trusted network.',
      steps: [
        'For Prometheus on the same host, point a scrape target at the HUD’s printed address and use /metrics. Check /api/health and the metric output before building graphs.',
        'For a phone, start the HUD with --lan, join the same network and scan the QR code in the Phone access panel. The code contains the LAN access key.',
        'Run the HUD on the Ollama host for that machine’s CPU and GPU counters. A remote Ollama API address supplies model data while hardware sampling stays local to the HUD process.'
      ],
      command: 'curl http://127.0.0.1:8765/metrics',
      links: [
        { label: 'Prometheus scrape setup', url: 'https://prometheus.io/docs/prometheus/latest/getting_started/' }
      ]
    }
  ],
  zh: [
    {
      id: 'connect',
      title: '连接 Ollama',
      description: '发起第一次本地请求，确认仪表盘正在读取这台机器的数据。',
      steps: [
        '打开 Ollama 桌面应用。如果没有 Ollama 服务在运行，可执行 ollama serve。下载一个适合本机运行的模型。',
        '启动已安装的 Rust 版 HUD，打开终端输出的网址。在「试飞基准测试」中选择已安装的模型，也可以另开终端执行 ollama run 生成回复。',
        '如果 HUD 显示 Ollama 离线，请检查 Ollama 主机上的 /api/version。服务地址有变更时，传入 --ollama HOST:PORT。'
      ],
      command: 'ollama pull qwen3:0.6b\nollama-hud --open',
      links: [
        { label: '下载 Ollama', url: 'https://ollama.com/download' },
        { label: 'Ollama 故障排查', url: 'https://docs.ollama.com/troubleshooting' }
      ]
    },
    {
      id: 'signals',
      title: '读懂实时推理指标',
      description: '先判断时间花在哪个阶段，再调整模型、上下文大小或硬件设置。',
      steps: [
        '加载耗时衡量模型初始化所需的时间。预填充吞吐率反映提示词的处理速度。解码吞吐率表示每秒生成的词元数。',
        '首词元延迟（TTFT）衡量等到第一段流式输出的时间。在「试飞基准测试」中，第一段输出可能是思考文本。',
        '观测其他客户端发出的请求时，详细阶段与耗时取决于能否读取推理进程数据或日志。破折号表示该项数据不可用。'
      ],
      links: [
        { label: 'Ollama 生成 API 与计时字段', url: 'https://docs.ollama.com/api/generate' },
        { label: 'Ollama 日志位置', url: 'https://docs.ollama.com/troubleshooting' }
      ]
    },
    {
      id: 'benchmark',
      title: '做可复现的基准测试',
      description: '在输入与运行条件一致的情况下比较两组结果。',
      steps: [
        '固定模型标签、提示词、上下文大小、输出上限和思考设置。除非测试的就是 Ollama 版本或硬件，否则也应保持两者一致。',
        '单独测量冷启动。冷启动模式会在每轮开始前请求卸载模型，请在没有其他请求的服务上运行，避免影响其他客户端。',
        '多次测量热启动，对比解码吞吐率的中位数（P50）及平均首词元延迟。评估解码吞吐率的 P95 时增加重复次数，并将报告和测试设置一起留存。'
      ],
      command: 'ollama-hud bench --model qwen3:0.6b --presets sprint --repeat 5 --ctx 4096 --max-tokens 128 --think off --json report.json --csv report.csv',
      links: [
        { label: 'Ollama 模型驻留与 keep_alive', url: 'https://docs.ollama.com/faq#how-do-i-keep-a-model-loaded-in-memory-or-make-it-unload-immediately' }
      ]
    },
    {
      id: 'batch',
      title: '复用长提示词',
      description: '在 Rust 版实时座舱中，对同一组资料批量提出相互独立的问题。',
      steps: [
        '进入「基准实验室」，选择模型和足够的上下文。取消勾选「冷启动」，点击「预热」，准备提示词时就能加载模型。下一次请求可能改变 10 分钟的空闲驻留时间。',
        '展开「批量推理」，点击「共享长文示例」。使用自己的资料时，用单独一行 --- 隔开完整提示词。把共同资料放在开头，问题放在末尾。',
        '固定种子后点击「批量运行」。座舱会将开头相似的请求排在一起，答案按输入顺序显示。点击「保存结果」可导出答案和计时。',
        '在相同的初始缓存状态下与「按输入顺序」对照。如果运行器已经缓存了所有资料，提速可能很小。答案是否正确仍需单独核对。'
      ],
      command: 'ollama-hud batch --model qwen3:0.6b --input prompts.json --seed 42',
      links: [
        { label: 'Ollama 生成 API 与缓存计数', url: 'https://docs.ollama.com/api/generate' }
      ]
    },
    {
      id: 'drafts',
      title: '测试投机解码',
      description: '局部改写会保留大段原文。兼容的运行器可以尝试从已有文本中找到后续候选词元，由模型一次验证多个候选。自由写作可能变慢。',
      steps: [
        '用下方命令启动独立引擎，设置仅影响本次本机进程。同时存在多个运行器时，日志可能无法区分任务。',
        '在「试飞基准测试」中选择「局部改写」并开始。在「层与缓存分配」中检查 ngram-simple。最近一次报告只代表运行器的历史观测，点击试飞记录中的「草稿采纳」可查看指定请求。',
        '在「研究实验室」的「座舱遥测」中核对任务 ID、端口、槽位、归属依据和逐请求计数。并发时可能归属不明。缺少日志不能认定为零候选。',
        '采纳率为采纳数除以提出数，拒绝率为拒绝数除以提出数。没有提出草稿时两者均为 N/A。贡献率以最终输出 token 数为分母，只有确认采纳的 token 进入最终输出才计算。'
      ],
      command: 'ollama-hud launch --speculative --open',
      links: []
    },
    {
      id: 'research',
      title: '运行投机解码 A/B 实验',
      description: '研究实验室对比关闭和开启 N-gram 投机解码的真实耗时。已发布的测量数据单独标注。回放模式无法启动新实验。',
      steps: [
        '按 Alt + L 打开研究实验室。在实时 Rust 座舱中选择「新建实验」和「投机解码 A/B」模板。建议先选一个本机模型、JSON 修改、一个上下文长度和六轮重复。若要复测全文复制，可选 512 token 格式对照。',
        '预览合成提示词，核对内存上限与时间预算。请在设备空闲时启动。座舱会隔离运行并统一预热各组，核对运行器实际设置。可在队列中暂停或取消。',
        '在「投机解码」中按模型和任务筛选。每个点对应一组已验证配对。横轴为实测采纳率，纵轴为基线耗时除以投机耗时。高于 1× 表示加速。无候选的任务另行列出。',
        '悬停或按方向键定位数据点，点击或按回车检查两次请求。点重合时可在详情顶部切换配对。核对输出长度、缓存复用和任务正确性。当前图表可导出 SVG 或 PNG。',
        '在「实验管理」中选择已保存的实验，导出完整 JSON、逐请求 CSV、独立 HTML 或可复用配置。下方命令需要导出的 experiment.json 和相同的本地模型。',
        '勾选同一硬件和后端的 2–6 个已完成实验，点击「对比所选实验」。只读视图会合并条件匹配的数据。在「回归检测」中选择基准和候选。修改条件后请再次对比，再保存本次对比的 JSON 或 CSV。'
      ],
      command: 'ollama-hud lab --config experiment.json',
      links: []
    },
    {
      id: 'parallel',
      title: '校准批量推理并发数',
      description: '在 Rust 版实时座舱里比较多种并发数。整批吞吐提高时，单条请求的首 token 延迟也可能变长。',
      steps: [
        '选择模型、上下文和思考模式。在服务空闲时点击「校准并发数」。预热 1 次后，用 24 条合成短请求分两轮测试 1、2、4 路并发，不会发送你输入的提示词。',
        '看吞吐量与首 token 延迟中位数，再决定是否「应用推荐值」。并行执行需要 Ollama 服务支持，且占用更多内存。更换模型、上下文或思考模式后推荐值失效。',
        '先将并发数设为 1，再用推荐值运行同一批任务。固定提示词、种子、模型和生成设置，比较总耗时和相同答案数。缓存状态与采样随机性都可能影响结果。',
        '如需合并重复任务，填写种子并勾选共用答案。同批完全相同的提示词只生成一次。整批吞吐量按实际生成的 token 数除以总耗时计算。导出的文件包含答案，分享前请检查。'
      ],
      links: []
    },
    {
      id: 'memory',
      title: '排查内存与显存压力',
      description: '长提示词拖慢推理时，检查分配的上下文大小和 CPU／GPU 分载情况。',
      steps: [
        '模型加载后执行 ollama ps。如果 Ollama 版本提供 PROCESSOR 和 CONTEXT 两列，可与 HUD 的内存及分载数据对照。',
        '在「试飞基准测试」中保持提示词和输出上限不变，调低请求的上下文大小。给全部输入词元及预计生成的回复留出足够空间。',
        '如果模型仍有部分计算落到 CPU，或系统开始换页，可改用更小的本地模型，或改用满足质量要求的低位宽量化版本，再重复测试。'
      ],
      command: 'ollama ps',
      links: [
        { label: 'Ollama 上下文长度与模型分载', url: 'https://docs.ollama.com/context-length' },
        { label: 'Ollama 硬件支持', url: 'https://docs.ollama.com/gpu' }
      ]
    },
    {
      id: 'thinking',
      title: '观测思考与工具调用',
      description: '明确模型设置，测量带思考或工具调用的推理流程。',
      steps: [
        '通过 /api/show 查看模型能力。在支持该字段的 Ollama 版本中，thinking.values 会列出模型接受的布尔值或命名档位。',
        '用同一条提示词对比模型的默认设置与受支持的自定义设置。收到首段流式输出与收到首段正文的时间可能不同。',
        '要观察工具调用，请使用支持 tools 参数的客户端向 Ollama Chat API 发送请求，再从 HUD 查看可用的本机遥测。「试飞基准测试」执行的是文本生成。'
      ],
      links: [
        { label: 'Ollama 思考控制', url: 'https://docs.ollama.com/capabilities/thinking' },
        { label: 'Ollama 工具调用', url: 'https://docs.ollama.com/capabilities/tool-calling' }
      ]
    },
    {
      id: 'record',
      title: '录制与回放遥测',
      description: '记录性能问题，在没有原模型或 GPU 的其他机器上复盘。',
      steps: [
        '在 Rust 版网页仪表盘启动录制，复现问题，随后停止并下载 JSON。将模型标签和运行设置随录制一起保留。',
        '使用 replay-info 检查录制文件，或开启回放模式。内置演示同样来自录制，反映的是录制时所用机器的状态。',
        '点击峰值停在采样解码速度最高的一帧。拖动时间轴或用方向键定位。Rust 服务的所有观看者共用同一进度。',
        '在试飞面板选两条记录进行对比。先核对输入长度、运行设置和功耗传感器覆盖范围，再分析差异。',
        '分享前请检查导出文件。导出会遮蔽常见用户主目录路径中的用户名。文件仍可能包含硬件、模型名称和遥测数据。'
      ],
      command: 'ollama-hud replay-info capture.json\nollama-hud --open --replay capture.json --replay-speed 0.5',
      links: []
    },
    {
      id: 'monitor',
      title: '用手机或 Prometheus 监控',
      description: '用 Rust 引擎采集本机指标，或在可信网络上多接一块监控屏。',
      steps: [
        '如果 Prometheus 与 HUD 在同一台机器，将抓取目标设为 HUD 输出的地址，路径用 /metrics。制作图表前先查看 /api/health 与指标输出。',
        '要用手机查看，给 HUD 加上 --lan 启动参数。连接同一网络后，用手机扫「手机访问」面板中的二维码。二维码包含局域网访问密钥。',
        '要采集 Ollama 主机的 CPU 和 GPU 数据，请把 HUD 运行在该主机上。指定远程 Ollama API 只会改变模型数据源，硬件采样仍在 HUD 所在的机器进行。'
      ],
      command: 'curl http://127.0.0.1:8765/metrics',
      links: [
        { label: '配置 Prometheus 抓取目标', url: 'https://prometheus.io/docs/prometheus/latest/getting_started/' }
      ]
    }
  ]
};
