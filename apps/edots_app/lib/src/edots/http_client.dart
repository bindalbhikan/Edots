import 'dart:async';
import 'dart:convert';

import 'package:http/http.dart' as http;

import 'client.dart';
import 'models.dart';

/// The real eDots routes on the app API, signed in with the app session token.
class HttpEdotsClient implements EdotsClient {
  HttpEdotsClient({
    required Uri baseUrl,
    required String? Function() token,
    http.Client? client,
  }) : _base = baseUrl,
       _readToken = token,
       _client = client ?? http.Client();

  final Uri _base;
  final String? Function() _readToken;
  final http.Client _client;

  void close() => _client.close();

  @override
  bool get isMock => false;

  Future<Map<String, dynamic>> _call(
    String method,
    String path, {
    Map<String, Object?>? body,
  }) async {
    final token = _readToken();
    if (token == null) throw const EdotsException('Sign in to continue.');
    final request = http.Request(method, _base.resolve(path))
      ..followRedirects = false
      ..headers['Accept'] = 'application/json'
      ..headers['Authorization'] = 'Bearer $token';
    if (body != null) {
      request.headers['Content-Type'] = 'application/json';
      request.body = jsonEncode(body);
    }
    final http.Response response;
    try {
      response = await http.Response.fromStream(
        await _client.send(request).timeout(const Duration(seconds: 25)),
      ).timeout(const Duration(seconds: 25));
    } on TimeoutException {
      throw const EdotsException('eDots took too long to answer. Try again.');
    } on http.ClientException {
      throw const EdotsException('Could not reach eDots. Check the internet.');
    }
    Object? decoded;
    try {
      decoded = response.body.isEmpty ? const {} : jsonDecode(response.body);
    } on FormatException {
      decoded = null;
    }
    final data = decoded is Map<String, dynamic>
        ? decoded
        : <String, dynamic>{};
    if (response.statusCode < 200 || response.statusCode >= 300) {
      final error = data['error'] ?? data['message'];
      throw EdotsException(
        error is String && error.isNotEmpty
            ? error
            : 'eDots said ${response.statusCode}.',
        status: response.statusCode,
        revision: data['revision'] is int ? data['revision'] as int : null,
      );
    }
    if (decoded is! Map<String, dynamic>) {
      throw const EdotsException('eDots sent an answer the app cannot read.');
    }
    return data;
  }

  String _id(String id) => Uri.encodeComponent(id);

  @override
  Future<ChatFeed> chat() async =>
      ChatFeed.fromJson(await _call('GET', '/api/edots/chat'));

  @override
  Future<({EdotsMessage message, EdotsTask? task})> send(
    String text, {
    String? taskId,
  }) async {
    final data = await _call(
      'POST',
      '/api/edots/chat',
      body: {'text': text.trim(), 'task_id': taskId},
    );
    final task = data['task'];
    return (
      message: EdotsMessage.fromJson(data['message'] as Map<String, dynamic>),
      task: task is Map<String, dynamic> ? EdotsTask.fromJson(task) : null,
    );
  }

  @override
  Future<List<EdotsTask>> tasks() async {
    final data = await _call('GET', '/api/edots/tasks');
    return (data['tasks'] as List? ?? const [])
        .whereType<Map<String, dynamic>>()
        .map(EdotsTask.fromJson)
        .toList();
  }

  @override
  Future<TaskDetail> task(String id) async =>
      TaskDetail.fromJson(await _call('GET', '/api/edots/tasks/${_id(id)}'));

  @override
  Future<EdotsTask> stopTask(String id) async {
    final data = await _call('POST', '/api/edots/tasks/${_id(id)}/stop');
    return EdotsTask.fromJson(data['task'] as Map<String, dynamic>);
  }

  @override
  Future<List<EdotsApproval>> approvals() async {
    final data = await _call('GET', '/api/edots/approvals?status=pending');
    return (data['approvals'] as List? ?? const [])
        .whereType<Map<String, dynamic>>()
        .map(EdotsApproval.fromJson)
        .toList();
  }

  @override
  Future<EdotsApproval> decide(String id, {required bool approve}) async {
    final data = await _call(
      'POST',
      '/api/edots/approvals/${_id(id)}',
      body: {'decision': approve ? 'approve' : 'reject'},
    );
    return EdotsApproval.fromJson(data['approval'] as Map<String, dynamic>);
  }

  @override
  Future<AiPriority> aiPriority() async =>
      AiPriority.fromJson(await _call('GET', '/api/edots/ai-priority'));

  @override
  Future<AiPriority> saveAiPriority(
    String tier,
    List<String> order, {
    Set<String> off = const {},
    required int revision,
  }) async => AiPriority.fromJson(
    await _call(
      'PUT',
      '/api/edots/ai-priority',
      body: {
        'tier': tier,
        'providers': [
          for (final name in order) {'name': name, 'on': !off.contains(name)},
        ],
        'revision': revision,
      },
    ),
  );

  @override
  Future<AgentCatalogue> agents() async =>
      AgentCatalogue.fromJson(await _call('GET', '/api/edots/agents'));

  @override
  Future<AgentProfile> saveAgent(AgentProfile profile) async {
    final data = profile.id.isEmpty
        ? await _call('POST', '/api/edots/agents', body: profile.toJson())
        : await _call(
            'PUT',
            '/api/edots/agents/${_id(profile.id)}',
            body: profile.toJson(),
          );
    return AgentProfile.fromJson(data['agent'] as Map<String, dynamic>);
  }

  @override
  Future<void> deleteAgent(String id) async {
    await _call('DELETE', '/api/edots/agents/${_id(id)}');
  }

  @override
  Future<AgentTestResult> testAgent(String id, String question) async =>
      AgentTestResult.fromJson(
        await _call(
          'POST',
          '/api/edots/agents/${_id(id)}/test',
          body: {'question': question.trim()},
        ),
      );

  @override
  Future<ConnectorList> listConnectors() async =>
      ConnectorList.fromJson(await _call('GET', '/api/edots/connectors'));

  @override
  Future<void> saveConnector(
    EdotsConnector connector, {
    required int revision,
  }) async {
    await _call(
      'PUT',
      '/api/edots/connectors/${_id(connector.id)}',
      body: {...connector.toJson(), 'revision': revision},
    );
  }

  @override
  Future<void> deleteConnector(String id) async {
    await _call('DELETE', '/api/edots/connectors/${_id(id)}');
  }

  @override
  Future<void> setConnectorToken(String id, String token) async {
    await _call(
      'PUT',
      '/api/edots/connectors/${_id(id)}/secret',
      body: {'token': token.trim()},
    );
  }

  @override
  Future<ConnectorOAuthResult> startConnectorOAuth(
    String id, {
    String? shop,
  }) async {
    final data = await _call(
      'POST',
      '/api/edots/connectors/${_id(id)}/oauth',
      body: {if (shop != null && shop.trim().isNotEmpty) 'shop': shop.trim()},
    );
    final result = ConnectorOAuthResult.fromJson(data);
    if (result == null) {
      throw const EdotsException('eDots did not send a sign-in page.');
    }
    return result;
  }

  @override
  Future<void> checkConnector(String id) async {
    await _call(
      'POST',
      '/api/edots/connectors/${_id(id)}/check',
      body: const {},
    );
  }
}
