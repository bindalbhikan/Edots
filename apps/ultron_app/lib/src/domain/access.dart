import 'package:flutter/foundation.dart';

const accessPermissions = <String, String>{
  'app.access': 'Open the app',
  'reports.read': 'View reports',
  'workflows.read': 'View workflows',
  'workflows.run': 'Request workflow runs',
  'approvals.read': 'View approvals',
  'approvals.decide': 'Approve or decline changes',
  'analytics.read': 'View analytics',
  'connections.read': 'View portal connections',
  'phone.manage': 'Manage Phone Work',
  'schedule.read': 'View schedules',
  'agent.chat': 'Chat with the agent',
  'agent.tools.read': 'Read agent tool results',
  'agent.tools.execute': 'Execute agent tools',
  'users.manage': 'Manage users and assign access (privileged)',
  'roles.manage': 'Create and edit role permissions (privileged)',
  'agent.manage': 'Change the agent\'s model settings (privileged)',
  'memory.manage': 'Remove notes from the agent\'s memory',
  'edots.read': 'View eDots tasks, costs and settings',
  'edots.manage': 'Change eDots agent profiles and provider order (privileged)',
};

String? permissionForPath(String path) => switch (path) {
  '/app/agent' => 'agent.chat',
  '/app/workflows' => 'workflows.read',
  '/app/reports' => 'reports.read',
  '/app/approvals' => 'approvals.read',
  '/app/analytics' => 'analytics.read',
  '/app/connections' => 'connections.read',
  '/app/schedule' => 'schedule.read',
  '/app/admin' => 'users.manage',
  '/app/roles' => 'roles.manage',
  '/app/control' => 'agent.tools.read',
  _ when path.startsWith('/app/edots') => 'agent.chat',
  _ => null,
};

@immutable
class AppUser {
  const AppUser({
    required this.id,
    required this.name,
    required this.email,
    this.username = '',
    required this.status,
    required this.roleId,
    required this.roleName,
    required this.revision,
    this.emailVerified = false,
    this.permissions = const [],
  });
  final String id, name, email, username, status, roleId, roleName;
  final int revision;
  final bool emailVerified;
  final List<String> permissions;
  bool allows(String permission) =>
      status == 'active' &&
      permissions.contains('app.access') &&
      permissions.contains(permission);
  bool get hasAppAccess => allows('app.access');
  factory AppUser.fromJson(Map<String, dynamic> json) => AppUser(
    id: json['id'] as String,
    name: json['name'] as String,
    email: json['email'] as String,
    username: json['username'] as String? ?? '',
    status: json['status'] as String,
    roleId: json['roleId'] as String,
    roleName: json['roleName'] as String,
    revision: json['revision'] as int,
    emailVerified: json['emailVerified'] == true || json['emailVerified'] == 1,
    permissions: List<String>.from(json['permissions'] as List? ?? const []),
  );
}

@immutable
class AccessRole {
  const AccessRole({
    required this.id,
    required this.name,
    required this.permissions,
    required this.revision,
  });
  final String id, name;
  final List<String> permissions;
  final int revision;
  bool get immutable => id == 'admin' || id == 'pending';
  factory AccessRole.fromJson(Map<String, dynamic> json) => AccessRole(
    id: json['id'] as String,
    name: json['name'] as String,
    permissions: List<String>.from(json['permissions'] as List),
    revision: json['revision'] as int,
  );
}

class UserPage {
  const UserPage(this.users, {this.hasMore = false});
  final List<AppUser> users;
  final bool hasMore;
}

/// The agent's model settings (services/app_api /api/agent/settings): what the Python agent uses
/// within 5 minutes, unless its AGENT_MODEL* variables are set.
@immutable
class AgentSettings {
  const AgentSettings({
    required this.model,
    required this.tier,
    required this.order,
    required this.revision,
    this.providers = const [],
    this.tiers = const ['smart', 'fast'],
  });
  final String model, tier;
  final List<String> order, providers, tiers;
  final int revision;
  bool get auto => model == 'auto';
  factory AgentSettings.fromJson(Map<String, dynamic> json) => AgentSettings(
    model: json['model'] as String,
    tier: json['tier'] as String,
    order: List<String>.from(json['order'] as List),
    revision: (json['revision'] as num).toInt(),
    providers: List<String>.from(json['providers'] as List? ?? const []),
    tiers: List<String>.from(json['tiers'] as List? ?? const ['smart', 'fast']),
  );
}

const providerLabels = <String, String>{
  'anthropic': 'Anthropic (Claude)',
  'openai': 'OpenAI',
  'google': 'Google AI Studio (Gemini)',
  'nvidia': 'NVIDIA',
  'groq': 'Groq',
  'cloudflare': 'Cloudflare Workers AI (free)',
};

/// One long-term note of the agent's memory.
@immutable
class AgentNote {
  const AgentNote({
    required this.id,
    required this.kind,
    required this.text,
    required this.tags,
    required this.source,
    required this.uses,
    required this.updated,
  });
  final String id, kind, text, source;
  final List<String> tags;
  final int uses;
  final DateTime updated;
  factory AgentNote.fromJson(Map<String, dynamic> json) => AgentNote(
    id: json['id'] as String,
    kind: json['kind'] as String,
    text: json['text'] as String,
    tags: List<String>.from(json['tags'] as List? ?? const []),
    source: json['source'] as String? ?? '',
    uses: (json['uses'] as num? ?? 0).toInt(),
    updated: DateTime.fromMillisecondsSinceEpoch(
      (json['updated'] as num? ?? 0).toInt() * 1000,
    ),
  );
}

class AgentMemory {
  const AgentMemory(this.notes, {this.counts = const {}});
  final List<AgentNote> notes;
  final Map<String, int> counts;
}

const noteKinds = <String, String>{
  'preference': 'Preferences',
  'fact': 'Facts',
  'decision': 'Decisions',
  'known_issue': 'Known issues',
  'incident': 'Incidents',
};

/// A phone in SMS only mode (services/app_api /api/admin/phones).
@immutable
class SmsPhone {
  const SmsPhone({
    required this.id,
    required this.name,
    required this.lastSeen,
    required this.sent,
    required this.blocked,
    required this.revision,
    this.appVersion = '',
    this.approved = true,
  });
  final String id, name, appVersion;
  final DateTime lastSeen;
  final int sent, revision;
  final bool blocked;

  /// False for a newly registered phone: its SMS wait until an administrator allows it (unblock).
  final bool approved;
  factory SmsPhone.fromJson(Map<String, dynamic> json) => SmsPhone(
    id: json['id'] as String,
    name: json['name'] as String,
    lastSeen: DateTime.fromMillisecondsSinceEpoch(
      (json['lastSeen'] as num).toInt(),
    ),
    sent: (json['sent'] as num? ?? 0).toInt(),
    blocked: json['blocked'] == true,
    revision: (json['revision'] as num? ?? 1).toInt(),
    appVersion: json['appVersion'] as String? ?? '',
    approved: json['approved'] != false,
  );
}

/// A phone in Agent mode (services/app_api /api/admin/phone-agents).
@immutable
class PhoneAgent {
  const PhoneAgent({
    required this.id,
    required this.device,
    required this.lastSeen,
    required this.revoked,
  });
  final String id, device;
  final DateTime? lastSeen;
  final bool revoked;
  factory PhoneAgent.fromJson(Map<String, dynamic> json) {
    final seen = (json['lastSeen'] as num? ?? 0).toInt();
    return PhoneAgent(
      id: json['id'] as String,
      device: json['device'] as String,
      lastSeen: seen > 0 ? DateTime.fromMillisecondsSinceEpoch(seen) : null,
      revoked: json['revoked'] == true,
    );
  }
}

/// One model API key added in the app (services/app_api /api/agent/keys); the key itself never comes back.
@immutable
class ApiKey {
  const ApiKey({
    required this.id,
    required this.provider,
    required this.label,
    required this.last4,
    required this.status,
    required this.restingUntil,
    this.lastError = '',
  });
  final String id, provider, label, last4, status, lastError;
  final DateTime? restingUntil;
  bool get resting =>
      status == 'limit' && (restingUntil?.isAfter(DateTime.now()) ?? false);
  factory ApiKey.fromJson(Map<String, dynamic> json) {
    final until = (json['restingUntil'] as num? ?? 0).toInt();
    return ApiKey(
      id: json['id'] as String,
      provider: json['provider'] as String,
      label: json['label'] as String? ?? '',
      last4: json['last4'] as String? ?? '',
      status: json['status'] as String? ?? 'ok',
      restingUntil: until > 0
          ? DateTime.fromMillisecondsSinceEpoch(until)
          : null,
      lastError: json['lastError'] as String? ?? '',
    );
  }
}

/// A few known models per provider, for the picker before the agent has read the provider's own list.
const knownModels = <String, List<String>>{
  'anthropic': ['claude-opus-5-5', 'claude-sonnet-5-5', 'claude-haiku-5-5'],
  'openai': ['gpt-5', 'gpt-5-mini'],
  // gemini-2.5-pro is retired (404), 23 Nov 2026
  'google': ['gemini-pro-latest', 'gemini-2.5-flash'],
  'nvidia': ['openai/gpt-oss-120b', 'openai/gpt-oss-20b'],
  'groq': ['openai/gpt-oss-120b', 'openai/gpt-oss-20b'],
  'cloudflare': ['@cf/openai/gpt-oss-120b', '@cf/openai/gpt-oss-20b'],
};
