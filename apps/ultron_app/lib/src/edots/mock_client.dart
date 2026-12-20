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
  final _connectors = <String, EdotsConnector>{
    for (final c in sampleConnectors) c.id: c,
  };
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
          'This changes something outside eDots, so it waits for your yes. '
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

  /// The worker's built-in directory (worker/connectors.js CATALOG).
  static const connectorCatalog = [
    ConnectorKind(
      kind: 'google',
      name: 'Google',
      type: 'builtin',
      auth: 'oauth',
      description:
          'Gmail, Google Drive, Google Calendar, Google Docs and Google Meet, '
          'one Google account each',
      services: ['gmail', 'drive', 'calendar', 'docs', 'meet'],
      multiple: true,
    ),
    ConnectorKind(
      kind: 'github',
      name: 'GitHub',
      auth: 'oauth',
      description:
          "Repositories, issues, pull requests and Actions through GitHub's "
          'MCP server',
      defaultUrl: 'https://api.githubcopilot.com/mcp/',
    ),
    ConnectorKind(
      kind: 'huggingface',
      name: 'Hugging Face',
      auth: 'oauth',
      description:
          "Models, datasets, Spaces and papers through Hugging Face's MCP "
          'server',
      defaultUrl: 'https://huggingface.co/mcp',
    ),
    ConnectorKind(
      kind: 'custom',
      name: 'MCP server',
      auth: 'oauth',
      description:
          'Any remote MCP server by its https URL: one-tap sign-in when it '
          'supports MCP OAuth, else a token or none',
      multiple: true,
    ),
    ConnectorKind(
      kind: 'amazon',
      name: 'Amazon Seller (India)',
      type: 'builtin',
      auth: 'oauth',
      description:
          'Orders, inventory and listings through the Selling Partner API '
          '(amazon.in)',
      multiple: true,
    ),
    ConnectorKind(
      kind: 'shopify',
      name: 'Shopify store',
      type: 'builtin',
      auth: 'oauth',
      description:
          'Orders, products and inventory through the Shopify Admin API',
      multiple: true,
    ),
    ConnectorKind(
      kind: 'myntra',
      name: 'Myntra seller',
      type: 'session',
      auth: 'session',
      description:
          "Ultron's Myntra workings on the session captured on the PC (MAIN, "
          'DBCC, FMCC, EXIM)',
      workings: [
        'vms',
        'myntraspf',
        'myntratat',
        'myntraads',
        'myntraexp',
        'myntrapay',
        'myntrareports',
        'myntrazerotd',
        'myntrahistory',
        'grouping',
        'mycalc',
      ],
      multiple: true,
    ),
    ConnectorKind(
      kind: 'ajio',
      name: 'AJIO seller',
      type: 'session',
      auth: 'session',
      description:
          "Ultron's AJIO workings, signed in with the workings' GitHub secrets",
      workings: ['ajiotat', 'ajiospf', 'ajioads', 'ticketfollowup'],
    ),
    ConnectorKind(
      kind: 'flipkart',
      name: 'Flipkart seller',
      type: 'session',
      auth: 'session',
      description:
          "Ultron's Flipkart workings, signed in with the workings' GitHub "
          'secrets',
      workings: ['fktat', 'fkprice', 'fklisting', 'fkcalc'],
    ),
    ConnectorKind(
      kind: 'meesho',
      name: 'Meesho supplier',
      type: 'session',
      auth: 'session',
      description: 'Coming: Ultron has no Meesho client yet',
      available: false,
    ),
    ConnectorKind(
      kind: 'nykaa',
      name: 'Nykaa seller',
      type: 'session',
      auth: 'session',
      description: 'Coming: Ultron has no Nykaa client yet',
      available: false,
    ),
  ];

  /// The session portals' rows the worker always lists (worker/connectors.js SESSION_ROWS).
  static const sessionRows = [
    ('myntra', 'myntra', 'MAIN'),
    ('myntra_dbcc', 'myntra', 'DBCC'),
    ('myntra_fmcc', 'myntra', 'FMCC'),
    ('myntra_exim', 'myntra', 'EXIM'),
    ('ajio', 'ajio', ''),
    ('flipkart', 'flipkart', ''),
    ('meesho', 'meesho', ''),
    ('nykaa', 'nykaa', ''),
  ];

  static final _sampleChecked = DateTime.utc(2026, 12, 20, 2, 31);

  static final sampleConnectors = [
    const EdotsConnector(
      id: 'google',
      kind: 'google',
      name: 'Google',
      auth: 'oauth',
      account: 'owner@example.com',
      services: ['gmail', 'drive', 'calendar'],
      config: {
        'services': ['gmail', 'drive', 'calendar'],
      },
      status: ConnectorStatus.connected,
      revision: 2,
      toolCache: [
        ConnectorTool(
          name: 'gmail_search',
          description: 'Search mail',
          readOnly: true,
        ),
        ConnectorTool(
          name: 'gmail_read',
          description: 'Read one mail',
          readOnly: true,
        ),
        ConnectorTool(
          name: 'gmail_draft',
          description: 'Save a draft; nothing is sent',
          readOnly: true,
        ),
        ConnectorTool(
          name: 'gmail_send',
          description: 'Send a mail',
          locked: true,
        ),
        ConnectorTool(
          name: 'drive_search',
          description: 'Search Drive',
          readOnly: true,
        ),
        ConnectorTool(
          name: 'drive_upload',
          description: 'Upload a file from the task folder',
        ),
        ConnectorTool(
          name: 'calendar_events',
          description: 'Events in a time range',
          readOnly: true,
        ),
        ConnectorTool(
          name: 'calendar_create',
          description: 'Create an event (invites people)',
          locked: true,
        ),
      ],
    ),
    const EdotsConnector(
      id: 'github',
      kind: 'github',
      name: 'GitHub',
      url: 'https://api.githubcopilot.com/mcp/',
      auth: 'oauth',
      account: 'sample-login',
      status: ConnectorStatus.connected,
      revision: 1,
      tools: {'create_issue': 'off'},
      toolCache: [
        ConnectorTool(
          name: 'search_repositories',
          description: 'Search repositories',
          readOnly: true,
        ),
        ConnectorTool(
          name: 'list_issues',
          description: 'List issues of a repository',
          readOnly: true,
        ),
        ConnectorTool(name: 'create_issue', description: 'Open an issue'),
        ConnectorTool(
          name: 'delete_file',
          description: 'Delete a file',
          locked: true,
        ),
      ],
    ),
    const EdotsConnector(
      id: 'huggingface',
      kind: 'huggingface',
      name: 'Hugging Face',
      url: 'https://huggingface.co/mcp',
      auth: 'oauth',
      revision: 1,
    ),
    EdotsConnector(
      id: 'myntra',
      kind: 'myntra',
      name: 'Myntra seller (MAIN)',
      auth: 'session',
      account: 'MAIN',
      config: const {'account': 'MAIN'},
      status: ConnectorStatus.connected,
      checked: _sampleChecked,
      revision: 1,
    ),
    EdotsConnector(
      id: 'myntra_dbcc',
      kind: 'myntra',
      name: 'Myntra seller (DBCC)',
      auth: 'session',
      account: 'DBCC',
      config: const {'account': 'DBCC'},
      status: ConnectorStatus.ended,
      lastError:
          'Myntra DBCC: the saved session ended - run myntra_session.py DBCC '
          'on the PC',
      checked: _sampleChecked,
      revision: 1,
    ),
    EdotsConnector(
      id: 'ajio',
      kind: 'ajio',
      name: 'AJIO seller',
      auth: 'session',
      status: ConnectorStatus.connected,
      checked: _sampleChecked,
      revision: 1,
    ),
    EdotsConnector(
      id: 'flipkart',
      kind: 'flipkart',
      name: 'Flipkart seller',
      auth: 'session',
      status: ConnectorStatus.error,
      lastError: 'Flipkart: the sign-in page did not load in 60 seconds',
      checked: _sampleChecked,
      revision: 1,
    ),
  ];

  /// The worker's list: the saved rows, then the session portals' rows nothing was saved for yet.
  @override
  Future<ConnectorList> listConnectors() async {
    for (final id in _signingIn) {
      final current = _connectors[id];
      if (current == null) continue;
      _connectors[id] = _withStatus(
        current,
        ConnectorStatus.connected,
        account: current.account.isNotEmpty
            ? current.account
            : switch (current.kind) {
                'google' => 'second@example.com',
                'amazon' => 'Sample seller (amazon.in)',
                'shopify' => current.shop,
                _ => 'sample-login',
              },
      );
    }
    _signingIn.clear();
    final saved = _connectors.values.toList()
      ..sort((a, b) {
        final byKind = a.kind.compareTo(b.kind);
        return byKind != 0 ? byKind : a.id.compareTo(b.id);
      });
    return ConnectorList(
      connectors: [
        ...saved,
        for (final (id, kind, account) in sessionRows)
          if (!_connectors.containsKey(id)) _virtualRow(id, kind, account),
      ],
      catalog: connectorCatalog,
    );
  }

  /// The connectors a sign-in page was handed out for: the sample counts them as signed in at the next list.
  final _signingIn = <String>{};

  /// The ids Check again was asked for, in order.
  final checks = <String>[];

  static EdotsConnector _virtualRow(String id, String kind, String account) {
    final k = connectorCatalog.firstWhere((c) => c.kind == kind);
    return EdotsConnector(
      id: id,
      kind: kind,
      name: account.isEmpty ? k.name : '${k.name} ($account)',
      auth: 'session',
      account: account,
      config: account.isEmpty ? const {} : {'account': account},
      status: k.coming ? ConnectorStatus.coming : ConnectorStatus.needsAuth,
      saved: false,
    );
  }

  static EdotsConnector _withStatus(
    EdotsConnector c,
    ConnectorStatus status, {
    String? account,
    String? auth,
    int? revision,
  }) => EdotsConnector(
    id: c.id,
    kind: c.kind,
    name: c.name,
    url: c.url,
    auth: auth ?? c.auth,
    header: c.header,
    account: account ?? c.account,
    services: c.services,
    config: c.config,
    tools: c.tools,
    toolCache: c.toolCache,
    enabled: c.enabled,
    status: status,
    checked: c.checked,
    revision: revision ?? c.revision,
  );

  @override
  Future<void> saveConnector(
    EdotsConnector connector, {
    required int revision,
  }) async {
    if (!RegExp(r'^[a-z][a-z0-9_]{1,31}$').hasMatch(connector.id)) {
      throw const EdotsException('Choose a valid connector name.');
    }
    final kind = connectorCatalog
        .where((k) => k.kind == connector.kind)
        .firstOrNull;
    if (kind == null) throw const EdotsException('bad kind');
    final session = sessionRows.where((r) => r.$1 == connector.id).firstOrNull;
    if (kind.isSession && session?.$2 != connector.kind) {
      throw EdotsException('${kind.name}: not one of its accounts.');
    }
    final current = _connectors[connector.id];
    final currentRevision = current?.revision ?? 0;
    if (revision != currentRevision) {
      throw EdotsException(
        'This connector changed somewhere else. Reload and try again.',
        status: 409,
        revision: currentRevision,
      );
    }
    if (current == null &&
        !kind.multiple &&
        _connectors.values.any((c) => c.kind == connector.kind)) {
      throw EdotsException(
        'There is already a ${kind.name} connector.',
        status: 409,
        revision: 0,
      );
    }
    var shop = connector.shop;
    if (connector.kind == 'shopify' && shop.isNotEmpty) {
      shop = _normalizeShop(shop) ?? '';
      if (shop.isEmpty) {
        throw const EdotsException(
          'The store must be its .myshopify.com name, e.g. '
          'yourstore.myshopify.com',
        );
      }
    }
    final virtual = session == null
        ? null
        : _virtualRow(session.$1, session.$2, session.$3);
    final noSignIn = connector.kind == 'custom' && connector.auth == 'none';
    _connectors[connector.id] = EdotsConnector(
      id: connector.id,
      kind: connector.kind,
      name: connector.name.isNotEmpty
          ? connector.name
          : (current?.name ?? virtual?.name ?? kind.name),
      url: connector.url.isNotEmpty ? connector.url : kind.defaultUrl,
      auth:
          current?.auth ??
          (kind.isSession
              ? 'session'
              : noSignIn
              ? 'none'
              : 'oauth'),
      header: connector.header,
      account: current?.account ?? virtual?.account ?? '',
      services: connector.services,
      config: {
        ...?current?.config,
        ...?virtual?.config,
        if (connector.kind == 'google') 'services': connector.services,
        if (shop.isNotEmpty) 'shop': shop,
      },
      tools: connector.tools,
      toolCache: current?.toolCache ?? const [],
      enabled: connector.enabled,
      status:
          current?.status ??
          (kind.coming
              ? ConnectorStatus.coming
              : noSignIn
              ? ConnectorStatus.connected
              : ConnectorStatus.needsAuth),
      lastError: current?.lastError ?? '',
      checked: current?.checked,
      revision: currentRevision + 1,
    );
  }

  static String? _normalizeShop(String input) {
    var s = input
        .trim()
        .toLowerCase()
        .replaceFirst(RegExp(r'^https?://'), '')
        .replaceFirst(RegExp(r'[/?#].*$'), '');
    if (!s.endsWith('.myshopify.com')) s = '$s.myshopify.com';
    return RegExp(r'^[a-z0-9][a-z0-9-]{0,60}\.myshopify\.com$').hasMatch(s)
        ? s
        : null;
  }

  @override
  Future<void> deleteConnector(String id) async {
    if (_connectors.remove(id) == null) {
      throw const EdotsException(
        'This connector is already gone.',
        status: 404,
      );
    }
  }

  @override
  Future<void> setConnectorToken(String id, String token) async {
    final current = _connectors[id];
    if (current == null) {
      throw const EdotsException('Add the connector first.', status: 404);
    }
    if (!const {'github', 'huggingface', 'custom'}.contains(current.kind)) {
      throw const EdotsException('Only an MCP connector takes a pasted token.');
    }
    if (token.trim().isEmpty) throw const EdotsException('Paste the token.');
    _connectors[id] = _withStatus(
      current,
      ConnectorStatus.connected,
      auth: 'token',
    );
  }

  /// Connector ids whose Connect answers "paste a token" (a server without a sign-in eDots can use).
  final oauthFallback = <String>{};

  @override
  Future<ConnectorOAuthResult> startConnectorOAuth(
    String id, {
    String? shop,
  }) async {
    final current = _connectors[id];
    if (current == null) {
      throw const EdotsException('Save the connector first', status: 404);
    }
    if (current.isSession) {
      throw const EdotsException(
        "This portal signs in through Ultron's own login; use Check again",
      );
    }
    if (current.kind == 'custom' && current.auth == 'none') {
      return const ConnectorOAuthConnected();
    }
    if (oauthFallback.contains(id)) {
      return const ConnectorOAuthFallback(
        'This server does not offer MCP sign-in; paste a token instead.',
      );
    }
    final state = 'sample-$id';
    final String url;
    switch (current.kind) {
      case 'shopify':
        final store = _normalizeShop(shop ?? current.shop);
        if (store == null) {
          throw const EdotsException(
            "Type the store's name, e.g. yourstore or yourstore.myshopify.com",
          );
        }
        _connectors[id] = current.copyWith(
          config: {...current.config, 'shop': store},
        );
        url = 'https://$store/admin/oauth/authorize?state=$state';
      case 'amazon':
        url =
            'https://sellercentral.amazon.in/apps/authorize/consent?state=$state';
      case 'github':
        url = 'https://github.com/login/oauth/authorize?state=$state';
      case 'huggingface':
        url = 'https://huggingface.co/oauth/authorize?state=$state';
      case 'custom':
        url = '${Uri.parse(current.url).origin}/authorize?state=$state';
      default:
        url = 'https://accounts.google.com/o/oauth2/v2/auth?state=$state';
    }
    _signingIn.add(id);
    return ConnectorOAuthUrl(url);
  }

  @override
  Future<void> checkConnector(String id) async {
    final row = (await listConnectors()).connectors
        .where((c) => c.id == id)
        .firstOrNull;
    if (row == null) throw const EdotsException('not found', status: 404);
    if (!row.isSession) {
      throw const EdotsException(
        'Check again is for the session portals (Myntra, AJIO, Flipkart)',
      );
    }
    if (row.status == ConnectorStatus.coming) {
      throw EdotsException('${row.name}: no client yet');
    }
    checks.add(id);
  }
}
