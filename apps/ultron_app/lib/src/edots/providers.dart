import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../data/cloudflare_repository.dart';
import '../state/providers.dart';
import 'client.dart';
import 'http_client.dart';
import 'mock_client.dart';
import 'models.dart';

/// `mock` (default until the eDots routes are live) or `live`: `--dart-define=EDOTS_API=live`.
const edotsApiMode = String.fromEnvironment('EDOTS_API', defaultValue: 'mock');

final edotsClientProvider = Provider<EdotsClient>((ref) {
  if (edotsApiMode != 'live') return MockEdotsClient();
  final repository = ref.watch(repositoryProvider);
  final client = HttpEdotsClient(
    baseUrl: Uri.parse(appApiUrl),
    token: () =>
        repository is CloudflareRepository ? repository.sessionToken : null,
  );
  ref.onDispose(client.close);
  return client;
});

final edotsChatProvider = FutureProvider<ChatFeed>(
  (ref) => ref.watch(edotsClientProvider).chat(),
);

final edotsTasksProvider = FutureProvider<List<EdotsTask>>(
  (ref) => ref.watch(edotsClientProvider).tasks(),
);

final edotsTaskProvider = FutureProvider.family<TaskDetail, String>(
  (ref, id) => ref.watch(edotsClientProvider).task(id),
);

final edotsApprovalsProvider = FutureProvider<List<EdotsApproval>>(
  (ref) => ref.watch(edotsClientProvider).approvals(),
);

final edotsPriorityProvider = FutureProvider<AiPriority>(
  (ref) => ref.watch(edotsClientProvider).aiPriority(),
);

final edotsAgentsProvider = FutureProvider<AgentCatalogue>(
  (ref) => ref.watch(edotsClientProvider).agents(),
);

/// Reloads everything a chat message, a decision or a stop can change.
void refreshEdots(WidgetRef ref, {String? taskId}) {
  ref.invalidate(edotsChatProvider);
  ref.invalidate(edotsTasksProvider);
  ref.invalidate(edotsApprovalsProvider);
  if (taskId != null) ref.invalidate(edotsTaskProvider(taskId));
}
