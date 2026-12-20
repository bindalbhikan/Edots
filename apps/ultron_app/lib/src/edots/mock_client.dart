import 'client.dart';
import 'models.dart';

/// An in-memory stand-in for the eDots routes, so the screens work before the core is hosted.
///
/// It answers at once (no timers), keeps everything in memory and never reaches a portal.
class MockEdotsClient implements EdotsClient {
  MockEdotsClient({DateTime Function()? clock})
    : _clock = clock ?? (() => DateTime.now().toUtc()) {
    _seed();
  }

  final DateTime Function() _clock;
  final _messages = <EdotsMessage>[];
  final _tasks = <String, EdotsTask>{};
  final _steps = <String, List<EdotsStep>>{};
  final _runs = <String, List<EdotsRun>>{};
  final _approvals = <String, EdotsApproval>{};
  final _agents = <String, AgentProfile>{};
  late AiPriority _priority;
  var _next = 100;

  String _id(String prefix) => '${prefix}_${_next++}';

  @override
  bool get isMock => true;

  static const providers = [
    AiProvider(id: 'groq', name: 'Groq', free: true, hasKey: true),
    AiProvider(id: 'gemini', name: 'Gemini', free: true, hasKey: true),
    AiProvider(id: 'openrouter', name: 'OpenRouter', free: true, hasKey: true),
    AiProvider(
      id: 'cloudflare',
      name: 'Cloudflare Workers AI',
      free: true,
      hasKey: true,
    ),
    AiProvider(id: 'deepseek', name: 'DeepSeek'),
    AiProvider(id: 'nvidia', name: 'NVIDIA', free: true),
    AiProvider(id: 'local', name: 'Local Gemma (llama.cpp)', free: true),
  ];

  static const tools = [
    AgentTool(
      id: 'start_runner',
      name: 'Start runner',
      description: 'Starts one of its allowed actions from agent.toml',
    ),
    AgentTool(
      id: 'wait_run',
      name: 'Wait for run',
      description: 'Waits for the run-finished callback',
    ),
    AgentTool(
      id: 'run_log',
      name: 'Run log and files',
      description: 'Reads a finished run\'s log and output',
    ),
    AgentTool(
      id: 'portal_call',
      name: 'Portal call',
      description: 'Calls a named API page in the registry; writes need a yes',
      outward: true,
    ),
    AgentTool(
      id: 'business_query',
      name: 'Business numbers',
      description: 'Sale, returns and GMV from saved data, read-only',
    ),
    AgentTool(
      id: 'find_order',
      name: 'Find order',
      description: 'One order across OMSGuru and the portals',
    ),
    AgentTool(
      id: 'run_query',
      name: 'Sandbox query',
      description: 'DuckDB SQL on copies of saved files',
    ),
    AgentTool(
      id: 'web_read',
      name: 'Read a web page',
      description: 'Plain fetch of a public page',
    ),
    AgentTool(
      id: 'scrape',
      name: 'Scrape public pages',
      description: 'Scrapling crawl of public buyer-side pages',
    ),
    AgentTool(
      id: 'knowledge_search',
      name: 'Knowledge search',
      description: 'Portal docs and bot docs',
    ),
  ];

  static const portals = ['ajio', 'myntra', 'flipkart', 'omsguru', 'meesho'];
  static const actions = [
    'ajio-tat',
    'ajio-spf',
    'ajio-pickup-tickets',
    'myntra-spf',
    'myntra-vms',
    'flipkart-tat',
    'business-report',
    'stock-out-alert',
    'inventory-push',
  ];

  void _seed() {
    final now = _clock();
    _priority = AiPriority(
      providers: providers,
      tiers: const {
        'fast': ['groq', 'gemini', 'openrouter', 'cloudflare'],
        'smart': ['gemini', 'openrouter', 'groq', 'cloudflare'],
        'strong': ['gemini', 'openrouter', 'deepseek', 'groq'],
        'tiny': ['local', 'cloudflare'],
      },
      revision: 1,
    );
    for (final profile in const [
      AgentProfile(
        id: 'ajio',
        name: 'AJIO',
        role: 'TAT, SPF claims, pickup tickets, ERP to OMSGuru returns',
        builtIn: true,
        tools: ['start_runner', 'wait_run', 'run_log', 'find_order'],
        actions: ['ajio-tat', 'ajio-spf', 'ajio-pickup-tickets'],
        portals: ['ajio', 'omsguru'],
        approvalRules: 'Raising pickup tickets needs my yes',
        dailyModelCalls: 200,
        dailyRuns: 20,
        revision: 1,
      ),
      AgentProfile(
        id: 'myntra',
        name: 'Myntra',
        role: 'SPF, VMS, calculator, grouping, ads, image update',
        builtIn: true,
        tools: ['start_runner', 'wait_run', 'run_log', 'portal_call'],
        actions: ['myntra-spf', 'myntra-vms'],
        portals: ['myntra'],
        dailyModelCalls: 200,
        dailyRuns: 20,
        revision: 1,
      ),
      AgentProfile(
        id: 'flipkart',
        name: 'Flipkart',
        role: 'TAT, Final TP price, listing file, calculator',
        builtIn: true,
        tools: ['start_runner', 'wait_run', 'run_log'],
        actions: ['flipkart-tat'],
        portals: ['flipkart'],
        revision: 1,
      ),
      AgentProfile(
        id: 'reports',
        name: 'Reports',
        role: 'Sale, business report, P&L, payment recon, MIS',
        builtIn: true,
        tier: 'smart',
        tools: ['start_runner', 'wait_run', 'run_log', 'business_query'],
        actions: ['business-report'],
        revision: 1,
      ),
      AgentProfile(
        id: 'stock',
        name: 'Stock',
        role: 'Stock-out alert, ready stock, inventory push, dead stock',
        builtIn: true,
        tools: ['start_runner', 'wait_run', 'business_query'],
        actions: ['stock-out-alert', 'inventory-push'],
        revision: 1,
      ),
      AgentProfile(
        id: 'runs',
        name: 'Runs',
        role: 'Watches finished runs and explains failures',
        builtIn: true,
        tools: ['run_log'],
        revision: 1,
      ),
      AgentProfile(
        id: 'analyst',
        name: 'Analyst',
        role: 'Dynamic workings with SQL on saved data',
        builtIn: true,
        tier: 'smart',
        tools: ['run_query', 'business_query'],
        revision: 1,
      ),
    ]) {
      _agents[profile.id] = profile;
    }

    const doneId = 't_1';
    _tasks[doneId] = EdotsTask(
      id: doneId,
      title: 'Sale today, all portals',
      status: TaskStatus.done,
      created: now.subtract(const Duration(hours: 3)),
      updated: now.subtract(const Duration(hours: 3)),
      result: 'Gross 412 pieces, net 318 after returns.',
      costTokens: 1840,
      agents: const ['reports'],
    );
    _steps[doneId] = [
      EdotsStep(
        id: 's_1',
        agent: 'coordinator',
        kind: 'plan',
        text: 'Known command: read today\'s saved sale numbers.',
        at: now.subtract(const Duration(hours: 3)),
      ),
      EdotsStep(
        id: 's_2',
        agent: 'reports',
        kind: 'tool_call',
        text: 'business_query: sale for today',
        at: now.subtract(const Duration(hours: 3)),
      ),
      EdotsStep(
        id: 's_3',
        agent: 'coordinator',
        kind: 'answer',
        text: 'Gross 412 pieces, net 318 after returns.',
        at: now.subtract(const Duration(hours: 3)),
      ),
    ];

    const waitingId = 't_2';
    _tasks[waitingId] = EdotsTask(
      id: waitingId,
      title: 'AJIO pickup tickets for late orders',
      status: TaskStatus.waitingYou,
      created: now.subtract(const Duration(minutes: 40)),
      updated: now.subtract(const Duration(minutes: 35)),
      costTokens: 3120,
      agents: const ['ajio'],
    );
    _steps[waitingId] = [
      EdotsStep(
        id: 's_4',
        agent: 'coordinator',
        kind: 'plan',
        text: 'AJIO agent: find orders past pickup date, propose tickets.',
        at: now.subtract(const Duration(minutes: 40)),
      ),
      EdotsStep(
        id: 's_5',
        agent: 'ajio',
        kind: 'report',
        text: '12 orders are past their pickup date.',
        at: now.subtract(const Duration(minutes: 36)),
      ),
    ];
    _runs[waitingId] = [
      EdotsRun(
        id: 'r_1',
        workflow: 'ajio-tat.yml',
        status: 'success',
        started: now.subtract(const Duration(minutes: 39)),
        finished: now.subtract(const Duration(minutes: 37)),
        files: const ['AJIO TAT.xlsx'],
      ),
    ];
    _approvals['a_1'] = EdotsApproval(
      id: 'a_1',
      taskId: waitingId,
      action: 'ajio-pickup-tickets',
      summary: 'Raise 12 AJIO pickup tickets for orders past their pickup date',
      status: ApprovalStatus.pending,
      inputs: const {'orders': '12', 'account': 'AJIO main'},
      expires: now.add(const Duration(hours: 23)),
    );

    const runningId = 't_3';
    _tasks[runningId] = EdotsTask(
      id: runningId,
      title: 'Nov P&L by portal',
      status: TaskStatus.waitingRun,
      created: now.subtract(const Duration(minutes: 12)),
      updated: now.subtract(const Duration(minutes: 10)),
      costTokens: 960,
      agents: const ['reports'],
    );
    _steps[runningId] = [
      EdotsStep(
        id: 's_6',
        agent: 'coordinator',
        kind: 'plan',
        text: 'Reports agent: start the business report for November.',
        at: now.subtract(const Duration(minutes: 12)),
      ),
    ];
    _runs[runningId] = [
      EdotsRun(
        id: 'r_2',
        workflow: 'business-report.yml',
        status: 'running',
        started: now.subtract(const Duration(minutes: 10)),
      ),
    ];

    _messages.addAll([
      EdotsMessage(
        id: 'm_1',
        fromUser: true,
        text: 'sale today',
        at: now.subtract(const Duration(hours: 3)),
        taskId: doneId,
      ),
      EdotsMessage(
        id: 'm_2',
        fromUser: false,
        text: 'Gross 412 pieces, net 318 after returns.',
        at: now.subtract(const Duration(hours: 3)),
        taskId: doneId,
      ),
      EdotsMessage(
        id: 'm_3',
        fromUser: true,
        text: 'AJIO late pickups ke tickets raise karo',
        at: now.subtract(const Duration(minutes: 40)),
        taskId: waitingId,
      ),
      EdotsMessage(
        id: 'm_4',
        fromUser: false,
        text:
            '12 orders are past their pickup date. Raising tickets needs '
            'your yes.',
        at: now.subtract(const Duration(minutes: 35)),
        taskId: waitingId,
        approvalIds: const ['a_1'],
      ),
    ]);
  }

  EdotsTask _task(String id) {
    final task = _tasks[id];
    if (task == null) {
      throw const EdotsException('This task does not exist.', status: 404);
    }
    return task;
  }

  @override
  Future<ChatFeed> chat() async => ChatFeed(
    messages: List.unmodifiable(_messages),
    approvals: Map.unmodifiable(_approvals),
  );

  static final _outward = RegExp(
    r'\b(raise|update|push|upload|send|change|ticket|claim)\b',
    caseSensitive: false,
  );

  @override
  Future<({EdotsMessage message, EdotsTask? task})> send(
    String text, {
    String? taskId,
  }) async {
    final clean = text.trim();
    if (clean.isEmpty) throw const EdotsException('Type a message first.');
    final now = _clock();
    final EdotsTask task;
    if (taskId != null && _tasks.containsKey(taskId)) {
      task = _task(taskId).copyWith(status: TaskStatus.working, updated: now);
    } else {
      final title = clean.length > 60 ? '${clean.substring(0, 57)}...' : clean;
      task = EdotsTask(
        id: _id('t'),
        title: title,
        status: TaskStatus.working,
        created: now,
        updated: now,
        agents: const ['reports'],
      );
    }
    final message = EdotsMessage(
      id: _id('m'),
      fromUser: true,
      text: clean,
      at: now,
      taskId: task.id,
    );
    _messages.add(message);
    (_steps[task.id] ??= []).add(
      EdotsStep(
        id: _id('s'),
        agent: 'coordinator',
        kind: 'plan',
        text:
            'Read the ask and planned the work (sample answer, no portal '
            'reached).',
        at: now,
      ),
    );
    final approvalIds = <String>[];
    var reply =
        'This is a sample answer: the eDots core is not connected yet, so '
        'nothing ran.';
    var updated = task.copyWith(status: TaskStatus.done, result: reply);
    if (_outward.hasMatch(clean)) {
      final approval = EdotsApproval(
        id: _id('a'),
        taskId: task.id,
        action: 'sample-outward-step',
        summary: 'Sample step for "$clean"',
        status: ApprovalStatus.pending,
        inputs: const {'mode': 'sample'},
        expires: now.add(const Duration(hours: 24)),
      );
      _approvals[approval.id] = approval;
      approvalIds.add(approval.id);
      reply =
          'This changes something outside Ultron, so it waits for your yes. '
          '(Sample: nothing will run.)';
      updated = task.copyWith(status: TaskStatus.waitingYou);
    }
    _tasks[task.id] = updated;
    _messages.add(
      EdotsMessage(
        id: _id('m'),
        fromUser: false,
        text: reply,
        at: now,
        taskId: task.id,
        approvalIds: approvalIds,
      ),
    );
    return (message: message, task: updated);
  }

  @override
  Future<List<EdotsTask>> tasks() async =>
      _tasks.values.toList()..sort((a, b) => b.updated.compareTo(a.updated));

  @override
  Future<TaskDetail> task(String id) async => TaskDetail(
    task: _task(id),
    steps: List.unmodifiable(_steps[id] ?? const <EdotsStep>[]),
    runs: List.unmodifiable(_runs[id] ?? const <EdotsRun>[]),
    approvals: _approvals.values
        .where((approval) => approval.taskId == id)
        .toList(),
  );

  @override
  Future<EdotsTask> stopTask(String id) async {
    final task = _task(id);
    if (!task.status.open) {
      throw const EdotsException('This task is already finished.');
    }
    final stopped = task.copyWith(
      status: TaskStatus.stopped,
      updated: _clock(),
    );
    _tasks[id] = stopped;
    for (final approval in _approvals.values.toList()) {
      if (approval.taskId == id && approval.pending) {
        _approvals[approval.id] = approval.decided(
          ApprovalStatus.expired,
          'Stopped',
        );
      }
    }
    return stopped;
  }

  @override
  Future<List<EdotsApproval>> approvals() async =>
      _approvals.values.where((approval) => approval.pending).toList();

  @override
  Future<EdotsApproval> decide(String id, {required bool approve}) async {
    final approval = _approvals[id];
    if (approval == null || !approval.pending) {
      throw const EdotsException(
        'This approval has expired or was already used.',
        status: 410,
      );
    }
    final decided = approval.decided(
      approve ? ApprovalStatus.approved : ApprovalStatus.rejected,
      'You',
    );
    _approvals[id] = decided;
    final taskId = approval.taskId;
    if (taskId != null && _tasks.containsKey(taskId)) {
      final now = _clock();
      final text = approve
          ? 'Approved. (Sample: nothing ran.)'
          : 'Rejected. Nothing was changed.';
      _tasks[taskId] = _task(taskId).copyWith(
        status: approve ? TaskStatus.done : TaskStatus.stopped,
        result: text,
        updated: now,
      );
      (_steps[taskId] ??= []).add(
        EdotsStep(
          id: _id('s'),
          agent: 'coordinator',
          kind: 'answer',
          text: text,
          at: now,
        ),
      );
      _messages.add(
        EdotsMessage(
          id: _id('m'),
          fromUser: false,
          text: text,
          at: now,
          taskId: taskId,
        ),
      );
    }
    return decided;
  }

  @override
  Future<AiPriority> aiPriority() async => _priority;

  @override
  Future<AiPriority> saveAiPriority(
    String tier,
    List<String> order, {
    Set<String> off = const {},
    required int revision,
  }) async {
    if (revision != _priority.revision) {
      throw EdotsException(
        'The order changed somewhere else. Reload and try again.',
        status: 409,
        revision: _priority.revision,
      );
    }
    _priority = AiPriority(
      providers: _priority.providers,
      tiers: {..._priority.tiers, tier: List.unmodifiable(order)},
      off: {..._priority.off, tier: Set.unmodifiable(off)},
      revision: _priority.revision + 1,
    );
    return _priority;
  }

  @override
  Future<AgentCatalogue> agents() async => AgentCatalogue(
    agents: _agents.values.toList(),
    tools: tools,
    portals: portals,
    actions: actions,
  );

  @override
  Future<AgentProfile> saveAgent(AgentProfile profile) async {
    if (profile.name.trim().isEmpty) {
      throw const EdotsException('Give the agent a name.');
    }
    if (profile.id.isEmpty) {
      final slug = profile.name
          .trim()
          .toLowerCase()
          .replaceAll(RegExp(r'[^a-z0-9]+'), '-')
          .replaceAll(RegExp(r'^-+|-+$'), '');
      final id = _agents.containsKey(slug) || slug.isEmpty
          ? _id('agent')
          : slug;
      final created = profile.copyWith(id: id, revision: 1);
      _agents[id] = created;
      return created;
    }
    final current = _agents[profile.id];
    if (current == null) {
      throw const EdotsException('This agent does not exist.', status: 404);
    }
    if (current.revision != profile.revision) {
      throw EdotsException(
        'This agent changed somewhere else. Reload and try again.',
        status: 409,
        revision: current.revision,
      );
    }
    final saved = AgentProfile(
      id: current.id,
      name: profile.name,
      role: profile.role,
      builtIn: current.builtIn,
      enabled: profile.enabled,
      tools: profile.tools,
      actions: profile.actions,
      portals: profile.portals,
      tier: profile.tier,
      approvalRules: profile.approvalRules,
      dailyModelCalls: profile.dailyModelCalls,
      dailyRuns: profile.dailyRuns,
      revision: current.revision + 1,
    );
    _agents[saved.id] = saved;
    return saved;
  }

  @override
  Future<void> deleteAgent(String id) async {
    final current = _agents[id];
    if (current == null) return;
    if (current.builtIn) {
      throw const EdotsException(
        'Built-in agents can be switched off, not deleted.',
        status: 400,
      );
    }
    _agents.remove(id);
  }

  @override
  Future<AgentTestResult> testAgent(String id, String question) async {
    final agent = _agents[id];
    if (agent == null) {
      throw const EdotsException('Save the agent before testing it.');
    }
    return AgentTestResult(
      answer:
          '${agent.name} would answer "${question.trim()}" with its '
          '${agent.tools.length} tools. (Sample: nothing ran.)',
      steps: [
        EdotsStep(
          id: _id('s'),
          agent: agent.id,
          kind: 'thought',
          text: 'Read-only test question.',
          at: _clock(),
        ),
      ],
    );
  }
}
