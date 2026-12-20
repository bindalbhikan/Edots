import 'dart:convert';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:material_ui/material_ui.dart';
import 'package:ultron_app/src/edots/ai_priority_screen.dart';
import 'package:ultron_app/src/edots/client.dart';
import 'package:ultron_app/src/edots/http_client.dart';
import 'package:ultron_app/src/edots/mock_client.dart';
import 'package:ultron_app/src/edots/models.dart';
import 'package:ultron_app/src/edots/providers.dart';
import 'package:ultron_app/src/edots/tasks_screen.dart';
import 'package:ultron_app/src/edots/widgets.dart';

Widget _app(Widget child, {Set<String>? access, EdotsClient? client}) =>
    ProviderScope(
      overrides: [
        edotsAccessProvider.overrideWithValue(
          access ?? {'agent.chat', 'approvals.decide', 'agent.manage'},
        ),
        edotsClientProvider.overrideWithValue(client ?? MockEdotsClient()),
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
}
