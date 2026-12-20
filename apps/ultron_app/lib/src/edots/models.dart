import 'package:flutter/foundation.dart';

/// Data shapes of the eDots app API (docs/edots/app-api.md).

/// ISO 8601 text, or Unix seconds as the eDots core stores them.
DateTime? _time(Object? value) => switch (value) {
  String text when text.isNotEmpty =>
    DateTime.tryParse(text) ??
        (int.tryParse(text) == null ? null : _time(int.parse(text))),
  int seconds when seconds > 0 => DateTime.fromMillisecondsSinceEpoch(
    seconds * 1000,
    isUtc: true,
  ),
  _ => null,
};

List<String> _strings(Object? value) =>
    value is List ? value.map((item) => '$item').toList() : const [];

String _string(Object? value, [String fallback = '']) =>
    value is String ? value : (value == null ? fallback : '$value');

int _int(Object? value, [int fallback = 0]) => switch (value) {
  int number => number,
  num number => number.toInt(),
  String text => int.tryParse(text) ?? fallback,
  _ => fallback,
};

enum TaskStatus {
  working('Working'),
  waitingYou('Waiting on you'),
  waitingRun('Waiting on a run'),
  done('Done'),
  failed('Failed'),
  stopped('Stopped');

  const TaskStatus(this.label);
  final String label;

  String get wire => switch (this) {
    TaskStatus.waitingYou => 'waiting_you',
    TaskStatus.waitingRun => 'waiting_run',
    _ => name,
  };

  bool get open =>
      this == TaskStatus.working ||
      this == TaskStatus.waitingYou ||
      this == TaskStatus.waitingRun;

  static TaskStatus parse(Object? value) => TaskStatus.values.firstWhere(
    (status) => status.wire == value,
    orElse: () => TaskStatus.working,
  );
}

enum ApprovalStatus {
  pending,
  approved,
  rejected,
  expired;

  static ApprovalStatus parse(Object? value) => ApprovalStatus.values
      .firstWhere((status) => status.name == value, orElse: () => pending);
}

@immutable
class EdotsMessage {
  const EdotsMessage({
    required this.id,
    required this.fromUser,
    required this.text,
    required this.at,
    this.taskId,
    this.approvalIds = const [],
  });
  final String id;
  final bool fromUser;
  final String text;
  final DateTime at;
  final String? taskId;
  final List<String> approvalIds;

  factory EdotsMessage.fromJson(Map<String, dynamic> json) => EdotsMessage(
    id: _string(json['id']),
    fromUser: json['role'] == 'user',
    text: _string(json['text']),
    at: _time(json['at']) ?? DateTime.now().toUtc(),
    taskId: json['task_id'] as String?,
    approvalIds: _strings(json['approval_ids']),
  );
}

@immutable
class EdotsTask {
  const EdotsTask({
    required this.id,
    required this.title,
    required this.status,
    required this.updated,
    this.source = 'app',
    this.created,
    this.result,
    this.costTokens = 0,
    this.costUsd = 0,
    this.agents = const [],
  });
  final String id, title, source;
  final double costUsd;
  final TaskStatus status;
  final DateTime updated;
  final DateTime? created;
  final String? result;
  final int costTokens;
  final List<String> agents;

  EdotsTask copyWith({TaskStatus? status, String? result, DateTime? updated}) =>
      EdotsTask(
        id: id,
        title: title,
        status: status ?? this.status,
        updated: updated ?? this.updated,
        source: source,
        created: created,
        result: result ?? this.result,
        costTokens: costTokens,
        costUsd: costUsd,
        agents: agents,
      );

  factory EdotsTask.fromJson(Map<String, dynamic> json) => EdotsTask(
    id: _string(json['id']),
    title: _string(json['title'], 'Task'),
    status: TaskStatus.parse(json['status']),
    updated: _time(json['updated']) ?? DateTime.now().toUtc(),
    source: _string(json['source'], 'app'),
    created: _time(json['created']),
    result: switch (json['result']) {
      String text when text.isNotEmpty => text,
      _ => null,
    },
    costTokens: _int(json['tokens'] ?? json['cost_tokens']),
    costUsd: (json['cost_usd'] as num?)?.toDouble() ?? 0,
    agents: _strings(json['agents']),
  );
}

@immutable
class EdotsStep {
  const EdotsStep({
    required this.id,
    required this.agent,
    required this.kind,
    required this.text,
    required this.at,
  });
  final String id, agent, kind, text;
  final DateTime at;

  factory EdotsStep.fromJson(Map<String, dynamic> json) => EdotsStep(
    id: _string(json['id'], '${json['at']}-${json['agent']}'),
    agent: _string(json['agent'], 'coordinator'),
    kind: _string(json['kind'], 'thought'),
    text: _string(json['text']),
    at: _time(json['at']) ?? DateTime.now().toUtc(),
  );
}

@immutable
class EdotsRun {
  const EdotsRun({
    required this.id,
    required this.workflow,
    required this.status,
    this.started,
    this.finished,
    this.files = const [],
  });
  final String id, workflow, status;
  final DateTime? started, finished;
  final List<String> files;

  factory EdotsRun.fromJson(Map<String, dynamic> json) => EdotsRun(
    id: _string(json['id']),
    workflow: switch (json['workflow']) {
      String name when name.isNotEmpty => name,
      _ => _string(json['action']),
    },
    status: _string(json['status'], 'queued'),
    started: _time(json['started']),
    finished: _time(json['finished']),
    files: _strings(json['files']),
  );
}

@immutable
class EdotsApproval {
  const EdotsApproval({
    required this.id,
    required this.action,
    required this.summary,
    required this.status,
    this.taskId,
    this.inputs = const {},
    this.expires,
    this.decidedBy,
  });
  final String id, action, summary;
  final ApprovalStatus status;
  final String? taskId, decidedBy;
  final Map<String, String> inputs;
  final DateTime? expires;

  bool get pending =>
      status == ApprovalStatus.pending &&
      (expires == null || expires!.isAfter(DateTime.now().toUtc()));

  EdotsApproval decided(ApprovalStatus value, String by) => EdotsApproval(
    id: id,
    action: action,
    summary: summary,
    status: value,
    taskId: taskId,
    inputs: inputs,
    expires: expires,
    decidedBy: by,
  );

  factory EdotsApproval.fromJson(Map<String, dynamic> json) => EdotsApproval(
    id: _string(json['id']),
    action: _string(json['action']),
    summary: _string(json['summary']),
    status: ApprovalStatus.parse(json['status']),
    taskId: switch (json['task_id']) {
      String id when id.isNotEmpty => id,
      _ => null,
    },
    inputs: json['inputs'] is Map
        ? (json['inputs'] as Map).map(
            (key, value) => MapEntry('$key', '$value'),
          )
        : const {},
    expires: _time(json['expires']),
    decidedBy: json['decided_by'] as String?,
  );
}

@immutable
class TaskDetail {
  const TaskDetail({
    required this.task,
    this.steps = const [],
    this.runs = const [],
    this.approvals = const [],
  });
  final EdotsTask task;
  final List<EdotsStep> steps;
  final List<EdotsRun> runs;
  final List<EdotsApproval> approvals;

  factory TaskDetail.fromJson(Map<String, dynamic> json) => TaskDetail(
    task: EdotsTask.fromJson(json['task'] as Map<String, dynamic>),
    steps: _list(json['steps'], EdotsStep.fromJson),
    runs: _list(json['runs'], EdotsRun.fromJson),
    approvals: _list(json['approvals'], EdotsApproval.fromJson),
  );
}

@immutable
class ChatFeed {
  const ChatFeed({this.messages = const [], this.approvals = const {}});
  final List<EdotsMessage> messages;
  final Map<String, EdotsApproval> approvals;

  factory ChatFeed.fromJson(Map<String, dynamic> json) => ChatFeed(
    messages: _list(json['messages'], EdotsMessage.fromJson),
    approvals: {
      for (final approval in _list(json['approvals'], EdotsApproval.fromJson))
        approval.id: approval,
    },
  );
}

@immutable
class AiProvider {
  const AiProvider({
    required this.id,
    required this.name,
    this.free = false,
    this.hasKey = false,
    this.restingUntil,
  });
  final String id, name;
  final bool free, hasKey;
  final DateTime? restingUntil;

  factory AiProvider.fromJson(Map<String, dynamic> json) => AiProvider(
    id: _string(json['id']),
    name: _string(json['name'], _string(json['id'])),
    free: json['free'] == true,
    hasKey: json['has_key'] == true,
    restingUntil: _time(json['resting_until']),
  );
}

const aiTiers = ['fast', 'smart', 'strong', 'tiny'];

const aiTierLabels = {
  'fast': 'Fast',
  'smart': 'Smart',
  'strong': 'Strong',
  'tiny': 'Tiny (local)',
};

@immutable
class AiPriority {
  const AiPriority({
    required this.providers,
    required this.tiers,
    required this.revision,
    this.off = const {},
    this.revisions = const {},
  });
  final List<AiProvider> providers;
  final Map<String, List<String>> tiers;

  /// Providers switched off per tier (they stay in the order, skipped by the router).
  final Map<String, Set<String>> off;

  /// One number for the whole answer: it changes whenever any tier changes.
  final int revision;

  /// Each tier's own revision, which a save of that tier must carry (the app API's `revisions`).
  final Map<String, int> revisions;

  /// The revision to send when saving [tier]: its own one, or [revision] when the server keeps only one.
  int revisionFor(String tier) => revisions[tier] ?? revision;

  bool isOn(String tier, String provider) =>
      !(off[tier]?.contains(provider) ?? false);

  AiProvider? provider(String id) =>
      providers.where((provider) => provider.id == id).firstOrNull;

  /// The tier's order, with every known provider that is missing from it added at the end.
  List<String> orderFor(String tier) {
    final order = [...?tiers[tier]];
    for (final provider in providers) {
      if (!order.contains(provider.id)) order.add(provider.id);
    }
    return order;
  }

  /// `tiers` holds either provider ids, or the core's switches `{"name": "groq", "on": true}`;
  /// `revisions` (optional) holds each tier's own revision.
  factory AiPriority.fromJson(Map<String, dynamic> json) {
    final tiers = <String, List<String>>{};
    final off = <String, Set<String>>{};
    final raw = json['tiers'];
    if (raw is Map) {
      raw.forEach((tier, value) {
        final order = <String>[];
        for (final item in value is List ? value : const []) {
          if (item is Map) {
            final name = _string(item['name'] ?? item['id']);
            if (name.isEmpty) continue;
            order.add(name);
            if (item['on'] == false) (off['$tier'] ??= {}).add(name);
          } else {
            order.add('$item');
          }
        }
        tiers['$tier'] = order;
      });
    }
    final rawRevisions = json['revisions'];
    return AiPriority(
      providers: _list(json['providers'], AiProvider.fromJson),
      tiers: tiers,
      off: off,
      revision: _int(json['revision']),
      revisions: {
        if (rawRevisions is Map)
          for (final entry in rawRevisions.entries)
            '${entry.key}': _int(entry.value),
      },
    );
  }
}

@immutable
class AgentTool {
  const AgentTool({
    required this.id,
    required this.name,
    this.description = '',
    this.outward = false,
  });
  final String id, name, description;
  final bool outward;

  factory AgentTool.fromJson(Map<String, dynamic> json) => AgentTool(
    id: _string(json['id']),
    name: _string(json['name'], _string(json['id'])),
    description: _string(json['description']),
    outward: json['outward'] == true,
  );
}

@immutable
class AgentProfile {
  const AgentProfile({
    this.id = '',
    required this.name,
    required this.role,
    this.builtIn = false,
    this.enabled = true,
    this.tools = const [],
    this.actions = const [],
    this.portals = const [],
    this.tier = 'fast',
    this.approvalRules = '',
    this.dailyModelCalls = 200,
    this.dailyRuns = 10,
    this.revision = 0,
  });
  final String id, name, role, tier, approvalRules;
  final bool builtIn, enabled;
  final List<String> tools, actions, portals;
  final int dailyModelCalls, dailyRuns, revision;

  AgentProfile copyWith({
    String? id,
    String? name,
    String? role,
    bool? enabled,
    List<String>? tools,
    List<String>? actions,
    List<String>? portals,
    String? tier,
    String? approvalRules,
    int? dailyModelCalls,
    int? dailyRuns,
    int? revision,
  }) => AgentProfile(
    id: id ?? this.id,
    name: name ?? this.name,
    role: role ?? this.role,
    builtIn: builtIn,
    enabled: enabled ?? this.enabled,
    tools: tools ?? this.tools,
    actions: actions ?? this.actions,
    portals: portals ?? this.portals,
    tier: tier ?? this.tier,
    approvalRules: approvalRules ?? this.approvalRules,
    dailyModelCalls: dailyModelCalls ?? this.dailyModelCalls,
    dailyRuns: dailyRuns ?? this.dailyRuns,
    revision: revision ?? this.revision,
  );

  Map<String, Object?> toJson() => {
    'name': name,
    'role': role,
    'enabled': enabled,
    'tools': tools,
    'actions': actions,
    'portals': portals,
    'tier': tier,
    'approval_rules': approvalRules,
    'daily_calls': dailyModelCalls,
    'daily_runs': dailyRuns,
    if (id.isNotEmpty) 'revision': revision,
  };

  factory AgentProfile.fromJson(Map<String, dynamic> json) => AgentProfile(
    id: _string(json['id'], _string(json['name'])),
    name: _string(json['name']),
    role: _string(json['role']),
    builtIn: json['built_in'] == true || json['builtin'] == true,
    enabled: json['enabled'] != false,
    tools: _strings(json['tools']),
    actions: _strings(json['actions']),
    portals: _strings(json['portals']),
    tier: _string(json['tier'], 'fast'),
    approvalRules: _string(json['approval_rules']),
    dailyModelCalls: _int(
      json['daily_calls'] ?? json['daily_model_calls'],
      200,
    ),
    dailyRuns: _int(json['daily_runs'], 10),
    revision: _int(json['revision']),
  );
}

@immutable
class AgentCatalogue {
  const AgentCatalogue({
    this.agents = const [],
    this.tools = const [],
    this.portals = const [],
    this.actions = const [],
  });
  final List<AgentProfile> agents;
  final List<AgentTool> tools;
  final List<String> portals, actions;

  factory AgentCatalogue.fromJson(Map<String, dynamic> json) => AgentCatalogue(
    agents: _list(json['agents'], AgentProfile.fromJson),
    tools: _list(json['tools'], AgentTool.fromJson),
    portals: _strings(json['portals']),
    actions: _strings(json['actions']),
  );
}

@immutable
class AgentTestResult {
  const AgentTestResult({required this.answer, this.steps = const []});
  final String answer;
  final List<EdotsStep> steps;

  factory AgentTestResult.fromJson(Map<String, dynamic> json) =>
      AgentTestResult(
        answer: _string(json['answer']),
        steps: _list(json['steps'], EdotsStep.fromJson),
      );
}

/// A connector's state, as the worker reports it.
enum ConnectorStatus {
  needsAuth('Needs sign-in'),
  connected('Connected'),
  ended('Sign-in ended'),
  error('Error'),
  coming('Coming soon');

  const ConnectorStatus(this.label);
  final String label;

  String get wire => switch (this) {
    ConnectorStatus.needsAuth => 'needs_auth',
    _ => name,
  };

  static ConnectorStatus parse(Object? value) => ConnectorStatus.values
      .firstWhere((s) => s.wire == value, orElse: () => needsAuth);
}

/// The three tool modes: `on` (free), `ask` (waits for Approve), `off`.
const connectorToolModes = ['on', 'ask', 'off'];

/// The kinds that sign in through Ultron's own portal login, never through eDots.
const sessionConnectorKinds = {'myntra', 'ajio', 'flipkart', 'meesho', 'nykaa'};

/// The kinds Connect signs in to through the provider's own page (the worker runs the OAuth).
const oauthConnectorKinds = {
  'google',
  'github',
  'huggingface',
  'custom',
  'amazon',
  'shopify',
};

/// One tool of a connector, from the last list the agent read.
@immutable
class ConnectorTool {
  const ConnectorTool({
    required this.name,
    this.description = '',
    this.readOnly = false,
    this.locked = false,
  });
  final String name, description;
  final bool readOnly;

  /// Always `ask`, whatever the owner chooses (sends in their name or deletes).
  final bool locked;

  /// The mode used when the owner has not chosen one.
  String get defaultMode => readOnly && !locked ? 'on' : 'ask';

  factory ConnectorTool.fromJson(Map<String, dynamic> json) => ConnectorTool(
    name: _string(json['name']),
    description: _string(json['description']),
    readOnly: json['read_only'] == true,
    locked: json['locked'] == true,
  );
}

/// One connected app (or one account of it), docs/edots/connectors.md.
@immutable
class EdotsConnector {
  const EdotsConnector({
    required this.id,
    required this.kind,
    this.name = '',
    this.url = '',
    this.auth = 'none',
    this.header = '',
    this.account = '',
    this.services = const [],
    this.config = const {},
    this.tools = const {},
    this.toolCache = const [],
    this.enabled = true,
    this.status = ConnectorStatus.needsAuth,
    this.lastError = '',
    this.checked,
    this.saved = true,
    this.revision = 0,
  });
  final String id, kind, name, url, auth, header, account, lastError;
  final List<String> services;

  /// Settings that are not secret: Google `services`, Shopify `shop`, a portal's `account` code, Amazon's
  /// `selling_partner_id` and `marketplace`.
  final Map<String, Object?> config;

  /// The owner's choices: tool name to `on`, `ask` or `off`.
  final Map<String, String> tools;
  final List<ConnectorTool> toolCache;
  final bool enabled;
  final ConnectorStatus status;

  /// The last login check of a session portal.
  final DateTime? checked;

  /// False for a session portal's row that the worker lists before anything was saved for it.
  final bool saved;
  final int revision;

  bool get connected => status == ConnectorStatus.connected;
  bool get isSession => sessionConnectorKinds.contains(kind);
  bool get isOAuth => oauthConnectorKinds.contains(kind);

  /// The Shopify store (`yourstore.myshopify.com`), when one was typed.
  String get shop => _string(config['shop']);

  /// A session portal's account code (`MAIN`, `DBCC`, ...), empty for a portal with one account.
  String get portalAccount {
    final code = _string(config['account']);
    return code.isNotEmpty ? code : (isSession ? account : '');
  }

  /// The mode a tool runs in: locked tools always ask.
  String modeOf(ConnectorTool tool) {
    if (tool.locked) return 'ask';
    final chosen = tools[tool.name];
    return connectorToolModes.contains(chosen) ? chosen! : tool.defaultMode;
  }

  EdotsConnector copyWith({
    String? name,
    String? url,
    String? header,
    List<String>? services,
    Map<String, Object?>? config,
    Map<String, String>? tools,
    bool? enabled,
    int? revision,
  }) => EdotsConnector(
    id: id,
    kind: kind,
    name: name ?? this.name,
    url: url ?? this.url,
    auth: auth,
    header: header ?? this.header,
    account: account,
    services: services ?? this.services,
    config: config ?? this.config,
    tools: tools ?? this.tools,
    toolCache: toolCache,
    enabled: enabled ?? this.enabled,
    status: status,
    lastError: lastError,
    checked: checked,
    saved: saved,
    revision: revision ?? this.revision,
  );

  /// The body of `PUT /api/edots/connectors/{id}` (the revision is added by the client). Only the config keys
  /// the app may set are sent: Google's services and the Shopify store.
  Map<String, Object?> toJson() => {
    'kind': kind,
    'name': name,
    'url': url,
    if (header.isNotEmpty) 'header': header,
    'config': {
      if (kind == 'google' && services.isNotEmpty) 'services': services,
      if (kind == 'shopify' && shop.isNotEmpty) 'shop': shop,
    },
    'tools': tools,
    'enabled': enabled,
  };

  factory EdotsConnector.fromJson(Map<String, dynamic> json) {
    final tools = json['tools'];
    final config = json['config'] is Map
        ? Map<String, Object?>.from(json['config'] as Map)
        : const <String, Object?>{};
    final services = _strings(json['services']);
    return EdotsConnector(
      id: _string(json['id']),
      kind: _string(json['kind'], 'custom'),
      name: _string(json['name'], _string(json['id'])),
      url: _string(json['url']),
      auth: _string(json['auth'], 'none'),
      header: _string(json['header']),
      account: _string(json['account']),
      services: services.isNotEmpty ? services : _strings(config['services']),
      config: config,
      tools: tools is Map
          ? {
              for (final entry in tools.entries)
                if (connectorToolModes.contains(entry.value))
                  '${entry.key}': entry.value as String,
            }
          : const {},
      toolCache: _list(json['tool_cache'], ConnectorTool.fromJson),
      enabled: json['enabled'] != false && json['enabled'] != 0,
      status: ConnectorStatus.parse(json['status']),
      lastError: _string(json['last_error']),
      checked: _time(json['checked']),
      saved: json['saved'] != false,
      revision: _int(json['revision']),
    );
  }
}

/// A kind of connector the owner can add (the worker's catalogue).
@immutable
class ConnectorKind {
  const ConnectorKind({
    required this.kind,
    required this.name,
    this.description = '',
    this.type = 'mcp',
    this.auth = 'none',
    this.services = const [],
    this.workings = const [],
    this.defaultUrl = '',
    this.multiple = false,
    this.available = true,
  });
  final String kind, name, description, auth, defaultUrl;

  /// `builtin` (Google, Amazon, Shopify), `mcp` (GitHub, Hugging Face, custom) or `session` (seller portals).
  final String type;
  final List<String> services;

  /// The Ultron workings a session portal runs.
  final List<String> workings;

  /// More than one account may be added (Google, Amazon, Shopify, custom, Myntra).
  final bool multiple;

  /// False while the worker lists the kind as `coming` (no client yet).
  final bool available;

  bool get coming => !available;
  bool get isSession => type == 'session';

  factory ConnectorKind.fromJson(Map<String, dynamic> json) => ConnectorKind(
    kind: _string(json['kind'], _string(json['id'])),
    name: _string(json['name'], _string(json['kind'])),
    description: _string(json['description']),
    type: _string(json['type'], 'mcp'),
    auth: _string(json['auth'], 'none'),
    services: _strings(json['services']),
    workings: _strings(json['workings']),
    defaultUrl: _string(json['default_url'], _string(json['url'])),
    multiple: json['multiple'] == true,
    available: json['status'] != 'coming',
  );
}

/// `GET /api/edots/connectors`.
@immutable
class ConnectorList {
  const ConnectorList({this.connectors = const [], this.catalog = const []});
  final List<EdotsConnector> connectors;
  final List<ConnectorKind> catalog;

  ConnectorKind? kind(String kind) =>
      catalog.where((k) => k.kind == kind).firstOrNull;

  /// Every row of a kind, saved or not, in the worker's order.
  List<EdotsConnector> rowsOf(String kind) =>
      connectors.where((c) => c.kind == kind).toList();

  factory ConnectorList.fromJson(Map<String, dynamic> json) => ConnectorList(
    connectors: _list(json['connectors'], EdotsConnector.fromJson),
    catalog: _list(json['catalog'], ConnectorKind.fromJson),
  );
}

/// What `POST /api/edots/connectors/{id}/oauth` answered.
sealed class ConnectorOAuthResult {
  const ConnectorOAuthResult();

  /// The worker's answer; null when it is none of the three.
  static ConnectorOAuthResult? fromJson(Map<String, dynamic> json) {
    final url = json['url'];
    if (url is String && url.startsWith('https://')) {
      return ConnectorOAuthUrl(url);
    }
    if (json['fallback'] == 'token') {
      return ConnectorOAuthFallback(_string(json['error']));
    }
    if (json['connected'] == true) return const ConnectorOAuthConnected();
    return null;
  }
}

/// The provider's sign-in page, to open in the browser.
final class ConnectorOAuthUrl extends ConnectorOAuthResult {
  const ConnectorOAuthUrl(this.url);
  final String url;
}

/// The server offers no sign-in eDots can use: a token is asked for, with the worker's reason.
final class ConnectorOAuthFallback extends ConnectorOAuthResult {
  const ConnectorOAuthFallback(this.error);
  final String error;
}

/// The server needs no sign-in at all; the connector is connected already.
final class ConnectorOAuthConnected extends ConnectorOAuthResult {
  const ConnectorOAuthConnected();
}

List<T> _list<T>(Object? value, T Function(Map<String, dynamic>) parse) =>
    value is List
    ? value.whereType<Map<String, dynamic>>().map(parse).toList()
    : <T>[];
