import 'dart:convert';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:material_ui/material_ui.dart';
import 'package:ultron_app/src/edots/ai_priority_screen.dart';
import 'package:ultron_app/src/edots/client.dart';
import 'package:ultron_app/src/edots/connectors_screen.dart';
import 'package:ultron_app/src/edots/http_client.dart';
import 'package:ultron_app/src/edots/mock_client.dart';
import 'package:ultron_app/src/edots/models.dart';
import 'package:ultron_app/src/edots/providers.dart';
import 'package:ultron_app/src/edots/tasks_screen.dart';
import 'package:ultron_app/src/edots/widgets.dart';

Widget _app(
  Widget child, {
  Set<String>? access,
  EdotsClient? client,
  List<Uri>? opened,
}) => ProviderScope(
  overrides: [
    edotsAccessProvider.overrideWithValue(
      access ?? {'agent.chat', 'approvals.decide', 'agent.manage'},
    ),
    edotsClientProvider.overrideWithValue(client ?? MockEdotsClient()),
    edotsOpenUrlProvider.overrideWithValue((url) async {
      opened?.add(url);
      return true;
    }),
  ],
  child: MaterialApp(home: Scaffold(body: child)),
);

void main() {
  group('models read the eDots core shapes', () {
    test('a task page with Unix seconds and the core field names', () {
      final page = TaskDetail.fromJson(
        jsonDecode('''
        {"task": {"id": "t1", "title": "Nov P&L", "source": "telegram", "chat": "1",
                  "status": "waiting_you", "created": 1766200000, "updated": 1766200600,
                  "result": "", "tokens": 812, "cost_usd": 0.0021},
         "steps": [{"task_id": "t1", "agent": "reports", "kind": "tool_call",
                    "text": "start_runner business-report", "at": 1766200100}],
         "runs": [{"id": "r1", "task_id": "t1", "action": "business-report", "workflow": "",
                   "inputs": {}, "status": "running", "started": 1766200100}],
         "approvals": [{"id": "a1", "task_id": "t1", "action": "ajio-pickup-tickets",
                        "inputs": {"orders": 12}, "summary": "Raise 12 tickets",
                        "status": "pending", "expires": 4102444800}]}
        ''') as Map<String, dynamic>,
      );
      expect(page.task.status, TaskStatus.waitingYou);
      expect(page.task.result, isNull);
      expect(page.task.costTokens, 812);
      expect(page.task.updated, DateTime.utc(2025, 12, 20, 3, 16, 40));
      expect(page.steps.single.kind, 'tool_call');
      expect(page.runs.single.workflow, 'business-report');
      expect(page.approvals.single.inputs, {'orders': '12'});
      expect(page.approvals.single.pending, isTrue);
    });

    test('AI priority takes the core switches and keeps off providers', () {
      final priority = AiPriority.fromJson({
        'providers': [
          {'id': 'groq', 'name': 'Groq', 'free': true, 'has_key': true},
          {'id': 'gemini', 'name': 'Gemini', 'free': true, 'has_key': true},
          {'id': 'openrouter', 'name': 'OpenRouter', 'free': true},
        ],
        'tiers': {
          'fast': [
            {'name': 'gemini', 'on': true},
            {'name': 'groq', 'on': false},
          ],
        },
        'revision': 7,
      });
      expect(priority.orderFor('fast'), ['gemini', 'groq', 'openrouter']);
      expect(priority.isOn('fast', 'groq'), isFalse);
      expect(priority.isOn('fast', 'gemini'), isTrue);
      expect(priority.revision, 7);
      expect(priority.revisionFor('fast'), 7);
    });

    test('AI priority saves a tier with its own revision when the app API gives them', () {
      final priority = AiPriority.fromJson({
        'providers': const <Object>[],
        'tiers': {
          'fast': ['groq'],
          'smart': ['google'],
        },
        'revisions': {'fast': 3, 'smart': 0, 'strong': 0, 'tiny': 1},
        'revision': 4,
      });
      expect(priority.revision, 4);
      expect(priority.revisionFor('fast'), 3);
      expect(priority.revisionFor('smart'), 0);
      expect(priority.revisionFor('unknown'), 4);
    });

    test('an agent profile from the core uses its name as the id', () {
      final profile = AgentProfile.fromJson({
        'name': 'ajio',
        'role': 'AJIO work',
        'tier': 'smart',
        'daily_calls': 150,
        'builtin': true,
      });
      expect(profile.id, 'ajio');
      expect(profile.builtIn, isTrue);
      expect(profile.dailyModelCalls, 150);
      expect(profile.toJson()['daily_calls'], 150);
    });
  });

  group('mock client', () {
    test('a message opens a task; an outward ask waits for a yes', () async {
      final client = MockEdotsClient();
      final sent = await client.send('Raise SPF claims for last week');
      expect(sent.task!.status, TaskStatus.waitingYou);
      final pending = await client.approvals();
      final mine = pending.where((a) => a.taskId == sent.task!.id).single;
      final decided = await client.decide(mine.id, approve: false);
      expect(decided.status, ApprovalStatus.rejected);
      expect(
        () => client.decide(mine.id, approve: true),
        throwsA(isA<EdotsException>()),
      );
      final page = await client.task(sent.task!.id);
      expect(page.task.status, TaskStatus.stopped);
    });

    test('AI order refuses a stale revision', () async {
      final client = MockEdotsClient();
      final first = await client.aiPriority();
      await client.saveAiPriority('fast', [
        'gemini',
        'groq',
      ], revision: first.revision);
      expect(
        () => client.saveAiPriority('fast', ['groq'], revision: first.revision),
        throwsA(isA<EdotsException>().having((e) => e.stale, 'stale', true)),
      );
    });

    test('a new agent is saved, built-in agents cannot be deleted', () async {
      final client = MockEdotsClient();
      final saved = await client.saveAgent(
        const AgentProfile(name: 'Meesho', role: 'Orders on Meesho'),
      );
      expect(saved.id, 'meesho');
      expect(
        (await client.agents()).agents.map((a) => a.id),
        contains('meesho'),
      );
      expect(() => client.deleteAgent('ajio'), throwsA(isA<EdotsException>()));
      await client.deleteAgent('meesho');
      expect(
        (await client.agents()).agents.map((a) => a.id),
        isNot(contains('meesho')),
      );
    });
  });

  test(
    'the HTTP client sends the session token and the core switches',
    () async {
      final seen = <String>[];
      final client = HttpEdotsClient(
        baseUrl: Uri.parse('https://api.example.test'),
        token: () => 'tok',
        client: MockClient((request) async {
          seen.add('${request.method} ${request.url.path}');
          expect(request.headers['Authorization'], 'Bearer tok');
          if (request.method == 'PUT') {
            final body = jsonDecode(request.body) as Map<String, dynamic>;
            expect(body['providers'], [
              {'name': 'groq', 'on': false},
              {'name': 'gemini', 'on': true},
            ]);
            return http.Response(
              jsonEncode({'error': 'Changed elsewhere', 'revision': 9}),
              409,
            );
          }
          return http.Response('{"tasks": []}', 200);
        }),
      );
      expect(await client.tasks(), isEmpty);
      await expectLater(
        client.saveAiPriority(
          'fast',
          ['groq', 'gemini'],
          off: {'groq'},
          revision: 8,
        ),
        throwsA(
          isA<EdotsException>()
              .having((e) => e.stale, 'stale', true)
              .having((e) => e.revision, 'revision', 9),
        ),
      );
      expect(seen, ['GET /api/edots/tasks', 'PUT /api/edots/ai-priority']);
    },
  );

  testWidgets('an approval card approves once', (tester) async {
    final client = MockEdotsClient();
    final approval = (await client.approvals()).first;
    await tester.pumpWidget(
      _app(
        SingleChildScrollView(child: ApprovalCard(approval: approval)),
        client: client,
      ),
    );
    expect(find.text('Needs your yes'), findsOneWidget);
    await tester.tap(find.text('Approve'));
    await tester.pumpAndSettle();
    expect(find.text('Approved'), findsOneWidget);
    expect(find.text('Approve'), findsNothing);
  });

  testWidgets('a role without approvals.decide sees no buttons', (
    tester,
  ) async {
    final client = MockEdotsClient();
    final approval = (await client.approvals()).first;
    await tester.pumpWidget(
      _app(
        SingleChildScrollView(child: ApprovalCard(approval: approval)),
        client: client,
        access: {'agent.chat'},
      ),
    );
    expect(find.text('Approve'), findsNothing);
    expect(find.text('Your role cannot approve changes.'), findsOneWidget);
  });

  testWidgets('the task board groups tasks', (tester) async {
    tester.view.physicalSize = const Size(1200, 2400);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    await tester.pumpWidget(_app(const EdotsTasksScreen()));
    await tester.pumpAndSettle();
    expect(find.text('Waiting on you (1)'), findsOneWidget);
    expect(find.text('Running (1)'), findsOneWidget);
    expect(find.text('Finished (1)'), findsOneWidget);
    expect(find.text('AJIO pickup tickets for late orders'), findsOneWidget);
  });

  testWidgets('the AI order saves after a provider is switched off', (
    tester,
  ) async {
    tester.view.physicalSize = const Size(1200, 2400);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    final client = MockEdotsClient();
    await tester.pumpWidget(
      _app(const EdotsAiPriorityScreen(), client: client),
    );
    await tester.pumpAndSettle();
    expect(find.text('Groq'), findsOneWidget);
    final save = find.byKey(const Key('edots-ai-save'));
    expect(tester.widget<FilledButton>(save).onPressed, isNull);
    await tester.tap(find.byType(Switch).first);
    await tester.pump();
    await tester.tap(save);
    await tester.pumpAndSettle();
    final saved = await client.aiPriority();
    expect(saved.revision, 2);
    expect(saved.isOn('fast', 'groq'), isFalse);
  });
  group('connectors', () {
    test('the worker shape is read, and locked tools always ask', () {
      final list = ConnectorList.fromJson(
        jsonDecode('''
        {"connectors": [{"id": "google_2", "kind": "google", "name": "Google 2", "auth": "oauth",
                         "account": "work@example.com", "services": ["drive"],
                         "tools": {"gmail_send": "on", "drive_upload": "on", "drive_read": "maybe"},
                         "tool_cache": [{"name": "gmail_send", "read_only": false, "locked": true},
                                        {"name": "drive_upload", "description": "Upload"},
                                        {"name": "drive_read", "read_only": true}],
                         "enabled": 1, "status": "error", "last_error": "Sign in again", "revision": 4}],
         "catalog": [{"kind": "google", "name": "Google", "auth": "oauth",
                      "services": ["gmail", "drive"], "multiple": true},
                     {"kind": "github", "name": "GitHub", "default_url": "https://api.githubcopilot.com/mcp/"}]}
        ''') as Map<String, dynamic>,
      );
      final google = list.connectors.single;
      expect(google.status, ConnectorStatus.error);
      expect(google.lastError, 'Sign in again');
      expect(google.enabled, isTrue);
      expect(google.tools, {'gmail_send': 'on', 'drive_upload': 'on'});
      final [send, upload, read] = google.toolCache;
      expect(google.modeOf(send), 'ask');
      expect(google.modeOf(upload), 'on');
      expect(google.modeOf(read), 'on');
      expect(list.kind('google')!.multiple, isTrue);
      expect(
        list.kind('github')!.defaultUrl,
        'https://api.githubcopilot.com/mcp/',
      );
    });

    test('the real worker GET answer is read', () {
      // As worker/connectors.js answers GET /api/edots/connectors: saved rows, then the session portals'
      // virtual rows, and the whole catalogue.
      final list = ConnectorList.fromJson(
        jsonDecode('''
        {"connectors": [
          {"id": "google", "kind": "google", "name": "Google", "url": "", "auth": "oauth",
           "header": "Authorization", "account": "owner@example.com",
           "config": {"services": ["gmail", "calendar"]}, "services": ["gmail", "calendar"],
           "tools": {}, "tool_cache": [], "enabled": true, "status": "connected", "last_error": "",
           "checked": null, "created": 1766200000, "updated": 1766200000, "revision": 3, "saved": true},
          {"id": "myntra_dbcc", "kind": "myntra", "name": "Myntra seller (DBCC)", "url": "", "auth": "session",
           "header": "Authorization", "account": "DBCC", "config": {"account": "DBCC"}, "services": [],
           "tools": {}, "tool_cache": [], "enabled": true, "status": "ended",
           "last_error": "Session ended - run myntra_session.py DBCC", "checked": 1766197800,
           "created": 1766197800, "updated": 1766197800, "revision": 1, "saved": true},
          {"id": "shopify", "kind": "shopify", "name": "teststore", "url": "", "auth": "oauth",
           "header": "Authorization", "account": "", "config": {"shop": "teststore.myshopify.com"},
           "services": [], "tools": {}, "tool_cache": [], "enabled": true, "status": "needs_auth",
           "last_error": "", "checked": null, "created": 1, "updated": 1, "revision": 1, "saved": true},
          {"id": "meesho", "kind": "meesho", "name": "Meesho supplier", "url": "", "auth": "session",
           "header": "Authorization", "account": "", "config": {}, "services": [], "tools": {},
           "tool_cache": [], "enabled": true, "status": "coming", "last_error": "", "checked": null,
           "created": 0, "updated": 0, "revision": 0, "saved": false}],
         "catalog": [
          {"kind": "myntra", "name": "Myntra seller", "type": "session", "auth": "session", "default_url": "",
           "multiple": true, "services": [], "workings": ["vms", "myntraspf"], "status": "available",
           "description": "Ultron's Myntra workings"},
          {"kind": "meesho", "name": "Meesho supplier", "type": "session", "auth": "session",
           "default_url": "", "multiple": false, "services": [], "workings": [], "status": "coming",
           "description": "Coming: Ultron has no Meesho client yet"},
          {"kind": "amazon", "name": "Amazon Seller (India)", "type": "builtin", "auth": "oauth",
           "default_url": "", "multiple": true, "services": [], "workings": [], "status": "available",
           "description": "Orders"}]}
        ''') as Map<String, dynamic>,
      );
      final [google, dbcc, shopify, meesho] = list.connectors;
      expect(google.services, ['gmail', 'calendar']);
      expect(google.saved, isTrue);
      expect(google.checked, isNull);
      expect(dbcc.status, ConnectorStatus.ended);
      expect(dbcc.isSession, isTrue);
      expect(dbcc.portalAccount, 'DBCC');
      expect(
        dbcc.checked,
        DateTime.fromMillisecondsSinceEpoch(1766197800000, isUtc: true),
      );
      expect(shopify.shop, 'teststore.myshopify.com');
      expect(shopify.toJson()['config'], {'shop': 'teststore.myshopify.com'});
      expect(meesho.status, ConnectorStatus.coming);
      expect(meesho.saved, isFalse);
      final myntra = list.kind('myntra')!;
      expect(myntra.isSession, isTrue);
      expect(myntra.workings, ['vms', 'myntraspf']);
      expect(list.kind('meesho')!.coming, isTrue);
      expect(list.kind('amazon')!.type, 'builtin');
      expect(list.kind('amazon')!.coming, isFalse);
      expect(list.rowsOf('myntra').single.id, 'myntra_dbcc');
    });

    test('the three answers of Connect', () {
      expect(
        ConnectorOAuthResult.fromJson({'url': 'https://accounts.google.com/x'}),
        isA<ConnectorOAuthUrl>().having(
          (r) => r.url,
          'url',
          'https://accounts.google.com/x',
        ),
      );
      expect(
        ConnectorOAuthResult.fromJson({
          'fallback': 'token',
          'error': 'This server does not offer MCP sign-in',
        }),
        isA<ConnectorOAuthFallback>().having(
          (r) => r.error,
          'error',
          'This server does not offer MCP sign-in',
        ),
      );
      expect(
        ConnectorOAuthResult.fromJson({'connected': true}),
        isA<ConnectorOAuthConnected>(),
      );
      expect(ConnectorOAuthResult.fromJson({'url': 'http://x.test'}), isNull);
      expect(ConnectorOAuthResult.fromJson(const {}), isNull);
    });

    test('ids, store names and the Myntra command', () {
      expect(nextConnectorId('google', ['github']), 'google');
      expect(nextConnectorId('google', ['google', 'google_2']), 'google_3');
      expect(customConnectorId('My Shop API!', const []), 'mcp_my_shop_api');
      expect(customConnectorId('', ['mcp_server']), 'mcp_server_2');
      final long = customConnectorId('x' * 60, const []);
      expect(RegExp(r'^[a-z][a-z0-9_]{1,31}$').hasMatch(long), isTrue);
      expect(shopifyStoreInput(' YourStore '), 'yourstore');
      expect(
        shopifyStoreInput('https://yourstore.myshopify.com/admin'),
        'yourstore.myshopify.com',
      );
      expect(shopifyStoreInput('bad store'), isNull);
      expect(
        myntraSessionCommand('dbcc'),
        'python scripts/myntra/myntra_session.py DBCC',
      );
      expect(
        myntraSessionCommand(''),
        'python scripts/myntra/myntra_session.py MAIN',
      );
    });

    test('the mock connects a token and refuses a stale save', () async {
      final client = MockEdotsClient();
      final before = await client.listConnectors();
      final hf = before.connectors.firstWhere((c) => c.id == 'huggingface');
      expect(hf.status, ConnectorStatus.needsAuth);
      await client.setConnectorToken('huggingface', 'hf_test_only');
      final after = await client.listConnectors();
      expect(
        after.connectors.firstWhere((c) => c.id == 'huggingface').connected,
        isTrue,
      );
      final github = after.connectors.firstWhere((c) => c.id == 'github');
      await client.saveConnector(github, revision: github.revision);
      expect(
        () => client.saveConnector(github, revision: github.revision),
        throwsA(isA<EdotsException>().having((e) => e.stale, 'stale', true)),
      );
    });

    test('the mock lists every kind like the worker', () async {
      final list = await MockEdotsClient().listConnectors();
      final status = {for (final c in list.connectors) c.id: c.status};
      expect(status['myntra'], ConnectorStatus.connected);
      expect(status['myntra_dbcc'], ConnectorStatus.ended);
      expect(status['ajio'], ConnectorStatus.connected);
      expect(status['flipkart'], ConnectorStatus.error);
      expect(status['meesho'], ConnectorStatus.coming);
      expect(status['nykaa'], ConnectorStatus.coming);
      expect(status['google'], ConnectorStatus.connected);
      expect(status.containsKey('amazon'), isFalse);
      expect(list.kind('amazon')!.multiple, isTrue);
      expect(list.kind('shopify'), isNotNull);
      expect(
        list.connectors.firstWhere((c) => c.id == 'myntra_dbcc').lastError,
        isNotEmpty,
      );
    });

    test('the HTTP client uses the connector routes', () async {
      final seen = <String>[];
      final bodies = <String, Object?>{};
      final client = HttpEdotsClient(
        baseUrl: Uri.parse('https://api.example.test'),
        token: () => 'tok',
        client: MockClient((request) async {
          final route = '${request.method} ${request.url.path}';
          seen.add(route);
          final body = request.body.isEmpty
              ? const <String, dynamic>{}
              : jsonDecode(request.body) as Map<String, dynamic>;
          bodies[route] = body;
          if (request.url.path.endsWith('/secret')) {
            expect(body, {'token': 'ghp_test_only'});
            return http.Response('{"connector": {"id": "github"}}', 200);
          }
          if (request.url.path.endsWith('/shopify/oauth')) {
            return http.Response(
              '{"url": "https://teststore.myshopify.com/admin/oauth/authorize?x=1"}',
              200,
            );
          }
          if (request.url.path.endsWith('/custom_x/oauth')) {
            return http.Response(
              '{"fallback": "token", "error": "No MCP sign-in here"}',
              200,
            );
          }
          if (request.url.path.endsWith('/oauth')) {
            return http.Response('{"connected": true}', 200);
          }
          if (request.url.path.endsWith('/check')) {
            return http.Response('{"started": true}', 200);
          }
          if (request.method == 'PUT') {
            expect(body['revision'], 3);
            expect(body['kind'], 'google');
            expect(body['config'], {
              'services': ['gmail'],
            });
            return http.Response('{"error": "stale", "revision": 4}', 409);
          }
          return http.Response('{"connectors": [], "catalog": []}', 200);
        }),
      );
      expect((await client.listConnectors()).connectors, isEmpty);
      await expectLater(
        client.saveConnector(
          const EdotsConnector(
            id: 'google',
            kind: 'google',
            services: ['gmail'],
          ),
          revision: 3,
        ),
        throwsA(isA<EdotsException>().having((e) => e.revision, 'revision', 4)),
      );
      await client.setConnectorToken('github', ' ghp_test_only ');
      expect(
        await client.startConnectorOAuth('shopify', shop: ' teststore '),
        isA<ConnectorOAuthUrl>(),
      );
      expect(
        await client.startConnectorOAuth('custom_x'),
        isA<ConnectorOAuthFallback>().having(
          (r) => r.error,
          'error',
          'No MCP sign-in here',
        ),
      );
      expect(
        await client.startConnectorOAuth('mcp_open'),
        isA<ConnectorOAuthConnected>(),
      );
      await client.checkConnector('myntra_dbcc');
      await client.deleteConnector('github');
      expect(seen, [
        'GET /api/edots/connectors',
        'PUT /api/edots/connectors/google',
        'PUT /api/edots/connectors/github/secret',
        'POST /api/edots/connectors/shopify/oauth',
        'POST /api/edots/connectors/custom_x/oauth',
        'POST /api/edots/connectors/mcp_open/oauth',
        'POST /api/edots/connectors/myntra_dbcc/check',
        'DELETE /api/edots/connectors/github',
      ]);
      expect(bodies['POST /api/edots/connectors/shopify/oauth'], {
        'shop': 'teststore',
      });
      expect(bodies['POST /api/edots/connectors/custom_x/oauth'], isEmpty);
    });

    Future<void> tall(WidgetTester tester) async {
      tester.view.physicalSize = const Size(1200, 5000);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.reset);
    }

    Future<void> tapIn(WidgetTester tester, Finder finder) async {
      await tester.ensureVisible(finder);
      await tester.pumpAndSettle();
      await tester.tap(finder);
      await tester.pumpAndSettle();
    }

    testWidgets('the directory is grouped like a connector store', (
      tester,
    ) async {
      await tall(tester);
      await tester.pumpWidget(_app(const EdotsConnectorsScreen()));
      await tester.pumpAndSettle();
      for (final heading in ['Seller portals', 'Developer', 'Directory']) {
        expect(find.text(heading), findsOneWidget);
      }
      expect(find.text('Custom MCP server'), findsNWidgets(2));
      expect(
        find.text('Google: Gmail, Drive, Calendar, Docs, Meet'),
        findsOneWidget,
      );
      expect(find.text('Myntra seller (4 accounts)'), findsOneWidget);
      expect(find.text('Connected (6)'), findsOneWidget);
      for (final kind in [
        'amazon',
        'myntra',
        'ajio',
        'flipkart',
        'meesho',
        'nykaa',
        'shopify',
        'google',
        'github',
        'huggingface',
        'custom',
      ]) {
        expect(find.byKey(Key('edots-dir-$kind')), findsOneWidget);
      }
      Finder inEntry(String kind, String text) => find.descendant(
        of: find.byKey(Key('edots-dir-$kind')),
        matching: find.text(text),
      );
      expect(inEntry('amazon', 'Connect'), findsOneWidget);
      expect(inEntry('amazon', 'Not connected'), findsOneWidget);
      expect(inEntry('google', 'Add another account'), findsOneWidget);
      expect(inEntry('github', 'Manage'), findsOneWidget);
      expect(inEntry('myntra', '1 of 4 connected'), findsOneWidget);
      expect(inEntry('flipkart', 'Error'), findsOneWidget);
      expect(inEntry('meesho', 'Coming soon'), findsOneWidget);
      expect(inEntry('nykaa', 'Coming soon'), findsOneWidget);
      // never a portal password field anywhere
      expect(find.byType(TextField), findsNothing);
    });

    testWidgets('Reconnect shows the Myntra command and starts the check', (
      tester,
    ) async {
      await tall(tester);
      final client = MockEdotsClient();
      await tester.pumpWidget(
        _app(const EdotsConnectorsScreen(), client: client),
      );
      await tester.pumpAndSettle();
      await tapIn(tester, find.byKey(const Key('edots-reconnect-myntra_dbcc')));
      expect(
        find.text('python scripts/myntra/myntra_session.py DBCC'),
        findsOneWidget,
      );
      expect(find.textContaining('Last check: '), findsOneWidget);
      expect(
        find.textContaining('the saved session ended'),
        findsAtLeastNWidgets(1),
      );
      expect(find.byType(TextField), findsNothing);
      await tapIn(tester, find.byKey(const Key('edots-check-again')));
      expect(client.checks, ['myntra_dbcc']);
      expect(
        find.text('Login check started, result in about 3 minutes'),
        findsOneWidget,
      );

      // AJIO: the GitHub secrets, never a password box
      await tapIn(tester, find.byKey(const Key('edots-connect-ajio')));
      expect(find.textContaining('AJIO_USERNAME and AJIO_PASSWORD'), findsOne);
      expect(find.byType(TextField), findsNothing);
    });

    testWidgets('Meesho is coming soon', (tester) async {
      await tall(tester);
      final client = MockEdotsClient();
      await tester.pumpWidget(
        _app(const EdotsConnectorsScreen(), client: client),
      );
      await tester.pumpAndSettle();
      await tapIn(tester, find.byKey(const Key('edots-connect-meesho')));
      expect(
        find.textContaining('Ultron has no client for this portal yet'),
        findsOneWidget,
      );
      expect(client.checks, isEmpty);
    });

    testWidgets('Connect opens the sign-in page and refreshes after it', (
      tester,
    ) async {
      await tall(tester);
      final opened = <Uri>[];
      await tester.pumpWidget(
        _app(const EdotsConnectorsScreen(), opened: opened),
      );
      await tester.pumpAndSettle();
      await tapIn(tester, find.byKey(const Key('edots-connect-amazon')));
      expect(opened.single.host, 'sellercentral.amazon.in');
      expect(find.byKey(const Key('edots-signin-banner')), findsOneWidget);
      await tapIn(tester, find.text('Done, refresh'));
      expect(find.byKey(const Key('edots-signin-banner')), findsNothing);
      expect(
        find.descendant(
          of: find.byKey(const Key('edots-dir-amazon')),
          matching: find.text('Add another account'),
        ),
        findsOneWidget,
      );

      // Shopify asks for the store, then the list reloads when the app comes back
      await tapIn(tester, find.byKey(const Key('edots-connect-shopify')));
      await tester.enterText(
        find.byKey(const Key('edots-shopify-store')),
        'TestStore',
      );
      await tapIn(tester, find.text('Continue to Shopify'));
      expect(opened.last.host, 'teststore.myshopify.com');
      expect(find.byKey(const Key('edots-signin-banner')), findsOneWidget);
      tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.resumed);
      await tester.pumpAndSettle();
      expect(find.byKey(const Key('edots-signin-banner')), findsNothing);
      expect(find.text('teststore is connected.'), findsOneWidget);
    });

    testWidgets('a token connects Hugging Face and a tool mode is saved', (
      tester,
    ) async {
      await tall(tester);
      final client = MockEdotsClient()..oauthFallback.add('huggingface');
      await tester.pumpWidget(
        _app(const EdotsConnectorsScreen(), client: client),
      );
      await tester.pumpAndSettle();
      expect(find.text('Connected (6)'), findsOneWidget);

      await tapIn(tester, find.byKey(const Key('edots-connect-huggingface')));
      expect(find.byKey(const Key('edots-token-reason')), findsOneWidget);
      await tester.enterText(
        find.byKey(const Key('edots-connector-token')),
        'hf_test_only',
      );
      await tester.pump();
      await tapIn(tester, find.text('Save token'));
      expect(find.text('Connected (7)'), findsOneWidget);
      expect(
        find.descendant(
          of: find.byKey(const Key('edots-dir-huggingface')),
          matching: find.text('Manage'),
        ),
        findsOneWidget,
      );

      await tapIn(
        tester,
        find.descendant(
          of: find.byKey(const Key('edots-tile-github')),
          matching: find.text('Tools'),
        ),
      );
      final save = find.byKey(const Key('edots-connector-save'));
      expect(tester.widget<FilledButton>(save).onPressed, isNull);
      await tester.tap(
        find.descendant(
          of: find.byKey(const Key('edots-tool-create_issue')),
          matching: find.text('On'),
        ),
      );
      await tester.pump();
      await tester.tap(save);
      await tester.pumpAndSettle();
      final github = (await client.listConnectors()).connectors.firstWhere(
        (c) => c.id == 'github',
      );
      expect(github.revision, 2);
      expect(github.tools['create_issue'], 'on');
      expect(github.tools.containsKey('delete_file'), isFalse);
    });

    testWidgets('a session portal lists its workings read only', (
      tester,
    ) async {
      await tall(tester);
      await tester.pumpWidget(_app(const EdotsConnectorsScreen()));
      await tester.pumpAndSettle();
      await tapIn(
        tester,
        find.descendant(
          of: find.byKey(const Key('edots-tile-ajio')),
          matching: find.text('Details'),
        ),
      );
      expect(find.byKey(const Key('edots-connector-workings')), findsOne);
      expect(find.text('ajiotat'), findsOneWidget);
      expect(
        find.text('Disconnect'),
        findsNWidgets(2),
      ); // google and github tiles only
    });
  });
}
