import 'models.dart';

/// A message the user can read; screens show [message] as it is.
class EdotsException implements Exception {
  const EdotsException(this.message, {this.status = 0, this.revision});
  final String message;
  final int status;

  /// The current revision, when a write was refused as stale (409).
  final int? revision;

  bool get stale => status == 409;

  @override
  String toString() => message;
}

/// What the eDots screens need from the app API (docs/edots/app-api.md).
abstract class EdotsClient {
  /// True for the in-memory stand-in used until the real routes exist.
  bool get isMock;

  Future<ChatFeed> chat();
  Future<({EdotsMessage message, EdotsTask? task})> send(
    String text, {
    String? taskId,
  });

  Future<List<EdotsTask>> tasks();
  Future<TaskDetail> task(String id);
  Future<EdotsTask> stopTask(String id);

  Future<List<EdotsApproval>> approvals();
  Future<EdotsApproval> decide(String id, {required bool approve});

  Future<AiPriority> aiPriority();
  Future<AiPriority> saveAiPriority(
    String tier,
    List<String> order, {
    Set<String> off = const {},
    required int revision,
  });

  Future<AgentCatalogue> agents();
  Future<AgentProfile> saveAgent(AgentProfile profile);
  Future<void> deleteAgent(String id);
  Future<AgentTestResult> testAgent(String id, String question);
}
