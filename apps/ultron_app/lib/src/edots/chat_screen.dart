import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';
import 'package:lucide_icons_flutter/lucide_icons.dart';
import 'package:material_ui/material_ui.dart';

import 'models.dart';
import 'providers.dart';
import 'widgets.dart';

/// Chat with eDots: one conversation; each real request becomes a task, and outward steps show as approval cards.
class EdotsChatScreen extends ConsumerStatefulWidget {
  const EdotsChatScreen({super.key});

  @override
  ConsumerState<EdotsChatScreen> createState() => _EdotsChatScreenState();
}

class _EdotsChatScreenState extends ConsumerState<EdotsChatScreen> {
  final _input = TextEditingController();
  final _scroll = ScrollController();
  bool _sending = false;

  /// A follow-up goes to this task instead of opening a new one.
  String? _taskId;

  @override
  void dispose() {
    _input.dispose();
    _scroll.dispose();
    super.dispose();
  }

  Future<void> _send() async {
    final text = _input.text.trim();
    if (text.isEmpty || _sending) return;
    setState(() => _sending = true);
    try {
      await ref.read(edotsClientProvider).send(text, taskId: _taskId);
      _input.clear();
      setState(() => _taskId = null);
      refreshEdots(ref);
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (_scroll.hasClients) {
          _scroll.animateTo(
            _scroll.position.maxScrollExtent,
            duration: const Duration(milliseconds: 250),
            curve: Curves.easeOut,
          );
        }
      });
    } catch (error) {
      if (mounted) showEdotsError(context, error);
    } finally {
      if (mounted) setState(() => _sending = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final feed = ref.watch(edotsChatProvider);
    final canChat = edotsCan(ref, 'agent.chat');
    final theme = Theme.of(context);
    final width = MediaQuery.sizeOf(context).width;
    final gutter = width < 600 ? 16.0 : 24.0;
    return Column(
      children: [
        Padding(
          padding: EdgeInsets.fromLTRB(gutter, 20, gutter, 0),
          child: const Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              EdotsTabs(current: '/app/edots'),
              SampleBanner(),
            ],
          ),
        ),
        Expanded(
          child: EdotsAsync<ChatFeed>(
            value: feed,
            onRetry: () => ref.invalidate(edotsChatProvider),
            builder: (data) {
              if (data.messages.isEmpty) {
                return Center(
                  child: Padding(
                    padding: const EdgeInsets.all(32),
                    child: Text(
                      'Ask eDots anything about your marketplaces, for '
                      'example "sale today" or "AJIO returns last week".',
                      textAlign: TextAlign.center,
                      style: theme.textTheme.bodyMedium,
                    ),
                  ),
                );
              }
              return ListView.builder(
                controller: _scroll,
                padding: EdgeInsets.symmetric(horizontal: gutter, vertical: 8),
                itemCount: data.messages.length,
                itemBuilder: (context, index) {
                  final message = data.messages[index];
                  return _Bubble(
                    message: message,
                    approvals: [
                      for (final id in message.approvalIds)
                        ?data.approvals[id],
                    ],
                    onFollowUp: message.taskId == null || message.fromUser
                        ? null
                        : () => setState(() => _taskId = message.taskId),
                  );
                },
              );
            },
          ),
        ),
        if (_taskId != null)
          Padding(
            padding: EdgeInsets.symmetric(horizontal: gutter),
            child: Row(
              children: [
                const Icon(LucideIcons.messageSquareShare, size: 16),
                const SizedBox(width: 6),
                Expanded(
                  child: Text(
                    'Follow-up on the same task',
                    style: theme.textTheme.bodySmall,
                  ),
                ),
                TextButton(
                  onPressed: () => setState(() => _taskId = null),
                  child: const Text('New task instead'),
                ),
              ],
            ),
          ),
        SafeArea(
          top: false,
          child: Padding(
            padding: EdgeInsets.fromLTRB(gutter, 8, gutter, 16),
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.end,
              children: [
                Expanded(
                  child: TextField(
                    key: const Key('edots-chat-input'),
                    controller: _input,
                    enabled: canChat && !_sending,
                    minLines: 1,
                    maxLines: 5,
                    textInputAction: TextInputAction.send,
                    onSubmitted: (_) => _send(),
                    decoration: InputDecoration(
                      hintText: canChat
                          ? 'Message eDots'
                          : 'Your role cannot chat with eDots',
                      border: OutlineInputBorder(
                        borderRadius: BorderRadius.circular(14),
                      ),
                    ),
                  ),
                ),
                const SizedBox(width: 8),
                IconButton.filled(
                  key: const Key('edots-chat-send'),
                  tooltip: 'Send',
                  onPressed: canChat && !_sending ? _send : null,
                  icon: _sending
                      ? const SizedBox(
                          width: 18,
                          height: 18,
                          child: CircularProgressIndicator(strokeWidth: 2),
                        )
                      : const Icon(LucideIcons.send, size: 18),
                ),
              ],
            ),
          ),
        ),
      ],
    );
  }
}

class _Bubble extends StatelessWidget {
  const _Bubble({
    required this.message,
    required this.approvals,
    required this.onFollowUp,
  });
  final EdotsMessage message;
  final List<EdotsApproval> approvals;
  final VoidCallback? onFollowUp;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final mine = message.fromUser;
    final maxWidth = MediaQuery.sizeOf(context).width * .8;
    return Align(
      alignment: mine ? Alignment.centerRight : Alignment.centerLeft,
      child: ConstrainedBox(
        constraints: BoxConstraints(maxWidth: maxWidth.clamp(240.0, 640.0).toDouble()),
        child: Padding(
          padding: const EdgeInsets.symmetric(vertical: 6),
          child: Column(
            crossAxisAlignment: mine
                ? CrossAxisAlignment.end
                : CrossAxisAlignment.start,
            children: [
              Container(
                padding: const EdgeInsets.symmetric(
                  horizontal: 14,
                  vertical: 10,
                ),
                decoration: BoxDecoration(
                  color: mine
                      ? scheme.primary.withValues(alpha: .12)
                      : scheme.surfaceContainerHighest.withValues(alpha: .6),
                  borderRadius: BorderRadius.circular(16),
                ),
                child: SelectableText(
                  message.text,
                  style: theme.textTheme.bodyLarge,
                ),
              ),
              for (final approval in approvals)
                ApprovalCard(approval: approval, compact: true),
              Padding(
                padding: const EdgeInsets.only(top: 2),
                child: Wrap(
                  crossAxisAlignment: WrapCrossAlignment.center,
                  spacing: 4,
                  children: [
                    Text(
                      '${mine ? 'You' : 'eDots'} · ${agoText(message.at)}',
                      style: theme.textTheme.bodySmall,
                    ),
                    if (message.taskId != null && !mine)
                      TextButton(
                        style: TextButton.styleFrom(
                          visualDensity: VisualDensity.compact,
                        ),
                        onPressed: () =>
                            context.go('/app/edots/tasks/${message.taskId}'),
                        child: const Text('Open task'),
                      ),
                    if (onFollowUp != null)
                      TextButton(
                        style: TextButton.styleFrom(
                          visualDensity: VisualDensity.compact,
                        ),
                        onPressed: onFollowUp,
                        child: const Text('Follow up'),
                      ),
                  ],
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
