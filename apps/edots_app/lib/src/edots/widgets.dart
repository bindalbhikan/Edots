import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';
import 'package:lucide_icons_flutter/lucide_icons.dart';
import 'package:material_ui/material_ui.dart';

import '../state/providers.dart';
import '../ui/components.dart';
import 'client.dart';
import 'models.dart';
import 'providers.dart';

/// The permissions the signed-in user holds (overridden in tests).
final edotsAccessProvider = Provider<Set<String>>((ref) {
  final user = ref.watch(authProvider).user;
  if (user == null) return const {};
  return {
    for (final permission in user.permissions)
      if (user.allows(permission)) permission,
  };
});

bool edotsCan(WidgetRef ref, String permission) =>
    ref.watch(edotsAccessProvider).contains(permission);

/// Agent profiles and the provider order: `agent.manage` or `edots.manage` (the app API accepts either).
bool edotsCanManage(WidgetRef ref) =>
    edotsCan(ref, 'agent.manage') || edotsCan(ref, 'edots.manage');

Tone taskTone(TaskStatus status) => switch (status) {
  TaskStatus.done => Tone.good,
  TaskStatus.waitingYou => Tone.warn,
  TaskStatus.failed => Tone.bad,
  TaskStatus.working || TaskStatus.waitingRun => Tone.neutral,
  TaskStatus.stopped => Tone.neutral,
};

String agoText(DateTime at, {DateTime? now}) {
  final gap = (now ?? DateTime.now().toUtc()).difference(at.toUtc());
  if (gap.inSeconds < 60) return 'just now';
  if (gap.inMinutes < 60) return '${gap.inMinutes} min ago';
  if (gap.inHours < 24) return '${gap.inHours} h ago';
  return '${gap.inDays} d ago';
}

String agentLabel(String agent) => switch (agent) {
  'coordinator' => 'eDots',
  'ajio' => 'AJIO',
  _ when agent.isEmpty => 'eDots',
  _ => agent[0].toUpperCase() + agent.substring(1),
};

void showEdotsError(BuildContext context, Object error) {
  if (!context.mounted) return;
  final text = error is EdotsException
      ? error.message
      : 'Something went wrong. Try again.';
  ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(text)));
}

/// A loading spinner, an error with a retry, or the data.
class EdotsAsync<T> extends StatelessWidget {
  const EdotsAsync({
    super.key,
    required this.value,
    required this.onRetry,
    required this.builder,
  });
  final AsyncValue<T> value;
  final VoidCallback onRetry;
  final Widget Function(T data) builder;

  @override
  Widget build(BuildContext context) => switch (value) {
    AsyncData(:final value) => builder(value),
    AsyncError(:final error) => Padding(
      padding: const EdgeInsets.all(24),
      child: NotePanel(
        error is EdotsException ? error.message : 'eDots could not be loaded.',
        warning: true,
        action: 'Try again',
        onAction: onRetry,
      ),
    ),
    _ => const Padding(
      padding: EdgeInsets.all(40),
      child: Center(child: CircularProgressIndicator()),
    ),
  };
}

/// Shown on every eDots screen while the app runs on the sample client.
class SampleBanner extends ConsumerWidget {
  const SampleBanner({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    if (!ref.watch(edotsClientProvider).isMock) return const SizedBox.shrink();
    return const Padding(
      padding: EdgeInsets.only(bottom: 16),
      child: NotePanel(
        'Sample data: the eDots core is not connected to the app yet, so '
        'nothing here reaches a portal.',
      ),
    );
  }
}

/// An outward step waiting for the owner's yes, with Approve and Reject.
class ApprovalCard extends ConsumerStatefulWidget {
  const ApprovalCard({super.key, required this.approval, this.compact = false});
  final EdotsApproval approval;
  final bool compact;

  @override
  ConsumerState<ApprovalCard> createState() => _ApprovalCardState();
}

class _ApprovalCardState extends ConsumerState<ApprovalCard> {
  bool _busy = false;
  EdotsApproval? _decided;

  Future<void> _decide(bool approve) async {
    setState(() => _busy = true);
    try {
      final result = await ref
          .read(edotsClientProvider)
          .decide(widget.approval.id, approve: approve);
      if (!mounted) return;
      setState(() => _decided = result);
      refreshEdots(ref, taskId: widget.approval.taskId);
    } catch (error) {
      if (mounted) showEdotsError(context, error);
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final approval = _decided ?? widget.approval;
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final canDecide = edotsCan(ref, 'approvals.decide');
    final (label, tone) = switch (approval.status) {
      ApprovalStatus.approved => ('Approved', Tone.good),
      ApprovalStatus.rejected => ('Rejected', Tone.bad),
      ApprovalStatus.expired => ('Expired', Tone.neutral),
      ApprovalStatus.pending when !approval.pending => (
        'Expired',
        Tone.neutral,
      ),
      ApprovalStatus.pending => ('Needs your yes', Tone.warn),
    };
    return Card(
      elevation: 0,
      margin: const EdgeInsets.symmetric(vertical: 6),
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(14),
        side: BorderSide(
          color: approval.pending
              ? scheme.tertiary.withValues(alpha: .6)
              : scheme.outlineVariant,
        ),
      ),
      child: Padding(
        padding: const EdgeInsets.all(14),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                Icon(LucideIcons.shieldCheck, size: 18, color: scheme.tertiary),
                const SizedBox(width: 8),
                Expanded(
                  child: Text(
                    approval.summary,
                    style: theme.textTheme.titleMedium,
                  ),
                ),
                StatusPill(label, tone: tone),
              ],
            ),
            if (!widget.compact && approval.inputs.isNotEmpty) ...[
              const SizedBox(height: 8),
              Wrap(
                spacing: 8,
                runSpacing: 4,
                children: [
                  for (final entry in approval.inputs.entries)
                    Chip(
                      visualDensity: VisualDensity.compact,
                      label: Text(
                        '${entry.key}: ${entry.value}',
                        style: const TextStyle(fontSize: 12),
                      ),
                    ),
                ],
              ),
            ],
            const SizedBox(height: 6),
            Text(
              approval.pending
                  ? 'Action: ${approval.action}. Nothing runs until you approve.'
                  : approval.decidedBy == null
                  ? 'Action: ${approval.action}.'
                  : 'Action: ${approval.action}. Decided by ${approval.decidedBy}.',
              style: theme.textTheme.bodySmall,
            ),
            if (approval.pending) ...[
              const SizedBox(height: 10),
              if (canDecide)
                Row(
                  mainAxisAlignment: MainAxisAlignment.end,
                  children: [
                    OutlinedButton(
                      onPressed: _busy ? null : () => _decide(false),
                      child: const Text('Reject'),
                    ),
                    const SizedBox(width: 8),
                    FilledButton(
                      onPressed: _busy ? null : () => _decide(true),
                      child: _busy
                          ? const SizedBox(
                              width: 16,
                              height: 16,
                              child: CircularProgressIndicator(strokeWidth: 2),
                            )
                          : const Text('Approve'),
                    ),
                  ],
                )
              else
                Text(
                  'Your role cannot approve changes.',
                  style: theme.textTheme.bodySmall,
                ),
            ],
          ],
        ),
      ),
    );
  }
}

/// A tab row shared by the eDots screens, so each part is one tap away.
class EdotsTabs extends StatelessWidget {
  const EdotsTabs({super.key, required this.current});
  final String current;

  static const items = [
    (label: 'Chat', path: '/app/edots', icon: LucideIcons.messageCircle),
    (label: 'Tasks', path: '/app/edots/tasks', icon: LucideIcons.listChecks),
    (label: 'Agents', path: '/app/edots/agents', icon: LucideIcons.bot),
    (label: 'AI order', path: '/app/edots/ai', icon: LucideIcons.cpu),
    (
      label: 'Connectors',
      path: '/app/edots/connectors',
      icon: LucideIcons.plug,
    ),
  ];

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.only(bottom: 16),
    child: SingleChildScrollView(
      scrollDirection: Axis.horizontal,
      child: Row(
        children: [
          for (final item in items)
            Padding(
              padding: const EdgeInsets.only(right: 8),
              child: ChoiceChip(
                avatar: Icon(item.icon, size: 16),
                label: Text(item.label),
                selected: item.path == current,
                onSelected: (_) {
                  if (item.path != current) context.go(item.path);
                },
              ),
            ),
        ],
      ),
    ),
  );
}
