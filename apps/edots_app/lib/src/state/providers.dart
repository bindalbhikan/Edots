import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../data/cloudflare_repository.dart';
import '../data/repository.dart';
import '../data/session_store.dart';
import '../domain/models.dart';

/// The app API (services/app_api). A seller's own build passes theirs with --dart-define=EDOTS_API_URL=...
const appApiUrl = String.fromEnvironment(
  'EDOTS_API_URL',
  defaultValue: 'https://ultron-app-api.bhikan-serein.workers.dev',
);

/// The first screen when no one is signed in: '/sms' when SMS only is on on this phone (main.dart asks Android
/// before the app starts), otherwise '/login'. A signed-in user always opens the app itself.
final startPathProvider = Provider<String>((ref) => '/login');

final repositoryProvider = Provider<EdotsRepository>((ref) {
  final repository = CloudflareRepository(
    baseUrl: Uri.parse(appApiUrl),
    store: const SecureSessionStore(),
    onUnauthorized: () {
      Future.microtask(() {
        if (ref.mounted) ref.read(authProvider.notifier).expire();
      });
    },
  );
  ref.onDispose(repository.close);
  return repository;
});

/// Light by default (the owner's emerald / mint reference); Profile switches to dark or the phone's setting.
final themeModeProvider = NotifierProvider<AppearanceController, ThemeMode>(
  AppearanceController.new,
);

class AppearanceController extends Notifier<ThemeMode> {
  @override
  ThemeMode build() => ThemeMode.light;
  void set(ThemeMode value) => state = value;
}

final authProvider = NotifierProvider<AuthController, SessionState>(
  AuthController.new,
);

class AuthController extends Notifier<SessionState> {
  int _request = 0;

  @override
  SessionState build() => const SessionState();

  Future<void> signIn(String username, String password) async {
    if (state.busy) return;
    final request = ++_request;
    state = const SessionState(busy: true);
    try {
      await ref.read(repositoryProvider).signIn(username, password);
      if (!ref.mounted || request != _request) return;
      state = SessionState(
        phase: SessionPhase.signedIn,
        user: ref.read(repositoryProvider).currentUser,
      );
    } on FrontendException catch (error) {
      if (ref.mounted && request == _request) {
        state = SessionState(error: error.message);
      }
    } catch (_) {
      if (ref.mounted && request == _request) {
        state = const SessionState(
          error: 'Sign-in could not finish. Try again.',
        );
      }
    }
  }

  /// Signed in on an earlier run: the kept user at once, then checked with the app API in the background
  /// (a session that ended there signs out with "Your session ended").
  Future<void> restore() async {
    final user = await ref.read(repositoryProvider).restoreSession();
    if (user == null || !ref.mounted || state.phase == SessionPhase.signedIn) {
      return;
    }
    state = SessionState(phase: SessionPhase.signedIn, user: user);
    unawaited(refreshAccess());
  }

  Future<void> signOut() async {
    ++_request;
    state = const SessionState();
    await ref.read(repositoryProvider).signOut();
    if (ref.mounted) ref.invalidate(workspaceProvider);
  }

  void expire() {
    ++_request;
    state = const SessionState(error: 'Your session ended. Sign in again.');
    ref.invalidate(workspaceProvider);
  }

  Future<void> refreshAccess() async {
    if (state.phase != SessionPhase.signedIn || state.busy) return;
    final request = ++_request;
    final previous = state.user;
    state = SessionState(
      phase: SessionPhase.signedIn,
      user: previous,
      busy: true,
    );
    try {
      final user = await ref.read(repositoryProvider).refreshUser();
      if (ref.mounted && request == _request) {
        state = SessionState(phase: SessionPhase.signedIn, user: user);
      }
    } on FrontendException catch (error) {
      if (ref.mounted && request == _request) {
        state = SessionState(
          phase: SessionPhase.signedIn,
          user: previous,
          error: error.message,
        );
      }
    }
  }
}

bool canAccess(WidgetRef ref, String permission) =>
    ref.watch(authProvider).user?.allows(permission) ?? false;

/// The live workspace (workflows, runs, approvals, reports, connections) and its actions.
final workspaceProvider =
    AsyncNotifierProvider<WorkspaceController, WorkspaceData>(
      WorkspaceController.new,
    );

class WorkspaceController extends AsyncNotifier<WorkspaceData> {
  final Set<String> _operations = {};

  @override
  Future<WorkspaceData> build() =>
      ref.watch(repositoryProvider).loadWorkspace();

  Future<void> _perform(
    String key,
    Future<WorkspaceData> Function(EdotsRepository) operation,
  ) async {
    if (!_operations.add(key)) {
      throw const FrontendException('This request is already in progress.');
    }
    try {
      final data = await operation(ref.read(repositoryProvider));
      if (ref.mounted) state = AsyncData(data);
    } finally {
      _operations.remove(key);
    }
  }

  Future<void> requestRun(
    String id, {
    required bool preview,
    Map<String, String> inputs = const {},
  }) => _perform(
    'run:$id',
    (repository) => repository.requestRun(id, preview: preview, inputs: inputs),
  );

  Future<void> decide(String id, ApprovalStatus decision) =>
      _perform('approval:$id', (repository) => repository.decide(id, decision));

  Future<void> sendMessage(String text) =>
      _perform('message', (repository) => repository.sendMessage(text));

  Future<void> refresh() =>
      _perform('refresh', (repository) => repository.loadWorkspace());
}
