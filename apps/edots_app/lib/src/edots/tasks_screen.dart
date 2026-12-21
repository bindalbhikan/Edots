import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';
import 'package:lucide_icons_flutter/lucide_icons.dart';
import 'package:material_ui/material_ui.dart';

import '../ui/components.dart';
import 'models.dart';
import 'providers.dart';
import 'widgets.dart';

/// The task board: what waits on you, what is running, what finished.
class EdotsTasksScreen extends ConsumerWidget {
  const EdotsTasksScreen({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final tasks = ref.watch(edotsTasksProvider);
    return RefreshIndicator(
      onRefresh: () async {
        ref.invalidate(edotsTasksProvider);
        await ref.read(edotsTasksProvider.future);
      },
      child: PageBody(
        children: [
          const EdotsTabs(current: '/app/edots/tasks'),
          const SampleBanner(),
          const PageHeading(
            'Tasks',
            subtitle: 'Every request to eDots, from the app and Telegram.',
          ),
          EdotsAsync<List<EdotsTask>>(
            value: tasks,
            onRetry: () => ref.invalidate(edotsTasksProvider),
            builder: (list) {
              if (list.isEmpty) {
                return const NotePanel(
                  'No tasks yet. Ask eDots something in Chat.',
                );
              }
              final groups = [
                (
                  'Waiting on you',
                  list.where((t) => t.status == TaskStatus.waitingYou),
                ),
                (
                  'Running',
                  list.where(
                    (t) =>
                        t.status == TaskStatus.working ||
                        t.status == TaskStatus.waitingRun,
                  ),
                ),
                ('Finished', list.where((t) => !t.status.open)),
              ];
              return Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  for (final (title, items) in groups)
                    if (items.isNotEmpty) ...[
                      SectionHeading('$title (${items.length})'),
                      for (final task in items) _TaskTile(task: task),
                      const SizedBox(height: 12),
                    ],
                ],
              );
            },
          ),
        ],
      ),
    );
  }
}

class _TaskTile extends StatelessWidget {
  const _TaskTile({required this.task});
  final EdotsTask task;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final agents = task.agents.map(agentLabel).join(', ');
    return Card(
      elevation: 0,
      margin: const EdgeInsets.symmetric(vertical: 4),
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(14),
        side: BorderSide(color: scheme.outlineVariant),
      ),
      child: ListTile(
        contentPadding: const EdgeInsets.symmetric(horizontal: 16, vertical: 4),
        title: Text(task.title, maxLines: 2, overflow: TextOverflow.ellipsis),
        subtitle: Text(
          [
            agoText(task.updated),
            if (agents.isNotEmpty) agents,
            if (task.source != 'app') 'from ${task.source}',
          ].join(' · '),
          style: theme.textTheme.bodySmall,
        ),
        trailing: StatusPill(task.status.label, tone: taskTone(task.status)),
        onTap: () => context.go('/app/edots/tasks/${task.id}'),
      ),
    );
  }
}

/// One task: its answer, what waits on you, the runners and every step.
class EdotsTaskScreen extends ConsumerStatefulWidget {
  const EdotsTaskScreen({super.key, required this.taskId});
  final String taskId;

  @override
  ConsumerState<EdotsTaskScreen> createState() => _EdotsTaskScreenState();
}

class _EdotsTaskScreenState extends ConsumerState<EdotsTaskScreen> {
  bool _stopping = false;

  Future<void> _stop() async {
    final yes = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('Stop this task?'),
        content: const Text(
          'eDots stops working on it, and any step waiting for your yes is '
          'dropped. Runs already started finish on their own.',
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context, false),
            child: const Text('Keep it'),
          ),
          FilledButton(
            onPressed: () => Navigator.pop(context, true),
            child: const Text('Stop task'),
          ),
        ],
      ),
    );
    if (yes != true || !mounted) return;
    setState(() => _stopping = true);
    try {
      await ref.read(edotsClientProvider).stopTask(widget.taskId);
      refreshEdots(ref, taskId: widget.taskId);
    } catch (error) {
      if (mounted) showEdotsError(context, error);
    } finally {
      if (mounted) setState(() => _stopping = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final detail = ref.watch(edotsTaskProvider(widget.taskId));
    final theme = Theme.of(context);
    final canChat = edotsCan(ref, 'agent.chat');
    return PageBody(
      maxWidth: 900,
      children: [
        Align(
          alignment: Alignment.centerLeft,
          child: TextButton.icon(
            onPressed: () => context.go('/app/edots/tasks'),
            icon: const Icon(LucideIcons.arrowLeft, size: 16),
            label: const Text('All tasks'),
          ),
        ),
        const SampleBanner(),
        EdotsAsync<TaskDetail>(
          value: detail,
          onRetry: () => ref.invalidate(edotsTaskProvider(widget.taskId)),
          builder: (page) {
            final task = page.task;
            final pending = page.approvals.where((a) => a.pending).toList();
            final decided = page.approvals.where((a) => !a.pending).toList();
            return Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                PageHeading(
                  task.title,
                  subtitle: [
                    'Updated ${agoText(task.updated)}',
                    if (task.agents.isNotEmpty)
                      task.agents.map(agentLabel).join(', '),
                    if (task.costTokens > 0) '${task.costTokens} tokens',
                    if (task.costUsd > 0)
                      'US\$${task.costUsd.toStringAsFixed(3)}',
                  ].join(' · '),
                  action: StatusPill(
                    task.status.label,
                    tone: taskTone(task.status),
                  ),
                ),
                if (task.result != null) ...[
                  const SectionHeading('Answer'),
                  Card(
                    elevation: 0,
                    color: theme.colorScheme.primary.withValues(alpha: .06),
                    child: Padding(
                      padding: const EdgeInsets.all(16),
                      child: SelectableText(
                        task.result!,
                        style: theme.textTheme.bodyLarge,
                      ),
                    ),
                  ),
                  const SizedBox(height: 12),
                ],
                if (pending.isNotEmpty) ...[
                  const SectionHeading('Waiting for your yes'),
                  for (final approval in pending)
                    ApprovalCard(approval: approval),
                  const SizedBox(height: 12),
                ],
                if (page.runs.isNotEmpty) ...[
                  const SectionHeading('Runs'),
                  for (final run in page.runs) _RunTile(run: run),
                  const SizedBox(height: 12),
                ],
                if (page.steps.isNotEmpty) ...[
                  const SectionHeading('Steps'),
                  for (final step in page.steps) _StepTile(step: step),
                  const SizedBox(height: 12),
                ],
                if (decided.isNotEmpty) ...[
                  const SectionHeading('Decided'),
                  for (final approval in decided)
                    ApprovalCard(approval: approval, compact: true),
                  const SizedBox(height: 12),
                ],
                if (task.status.open && canChat)
                  Align(
                    alignment: Alignment.centerRight,
                    child: OutlinedButton.icon(
                      onPressed: _stopping ? null : _stop,
                      icon: const Icon(LucideIcons.circleStop, size: 16),
                      label: const Text('Stop task'),
                    ),
                  ),
              ],
            );
          },
        ),
      ],
    );
  }
}

class _RunTile extends StatelessWidget {
  const _RunTile({required this.run});
  final EdotsRun run;

  @override
  Widget build(BuildContext context) {
    final tone = switch (run.status) {
      'success' => Tone.good,
      'failure' || 'failed' || 'cancelled' => Tone.bad,
      _ => Tone.neutral,
    };
    final when = run.finished ?? run.started;
    return ListTile(
      contentPadding: EdgeInsets.zero,
      leading: const Icon(LucideIcons.play, size: 18),
      title: Text(run.workflow),
      subtitle: Text(
        [
          if (when != null) agoText(when),
          if (run.files.isNotEmpty) run.files.join(', '),
        ].join(' · '),
        style: Theme.of(context).textTheme.bodySmall,
      ),
      trailing: StatusPill(run.status, tone: tone),
    );
  }
}

class _StepTile extends StatelessWidget {
  const _StepTile({required this.step});
  final EdotsStep step;

  IconData get _icon => switch (step.kind) {
    'plan' => LucideIcons.listChecks,
    'tool_call' => LucideIcons.zap,
    'report' => LucideIcons.fileText,
    'check' => LucideIcons.circleCheck,
    'answer' => LucideIcons.messageCircle,
    'error' => LucideIcons.circleAlert,
    _ => LucideIcons.brain,
  };

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 6),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Icon(
            _icon,
            size: 16,
            color: step.kind == 'error'
                ? theme.colorScheme.error
                : theme.colorScheme.onSurfaceVariant,
          ),
          const SizedBox(width: 10),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  '${agentLabel(step.agent)} · ${step.kind.replaceAll('_', ' ')}'
                  ' · ${agoText(step.at)}',
                  style: theme.textTheme.bodySmall,
                ),
                const SizedBox(height: 2),
                SelectableText(step.text, style: theme.textTheme.bodyMedium),
              ],
            ),
          ),
        ],
      ),
    );
  }
}
