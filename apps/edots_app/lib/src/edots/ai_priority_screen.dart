import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:lucide_icons_flutter/lucide_icons.dart';
import 'package:material_ui/material_ui.dart';

import '../ui/components.dart';
import 'client.dart';
import 'models.dart';
import 'providers.dart';
import 'widgets.dart';

/// The owner's AI provider order per tier: eDots tries them top to bottom and skips any without a key.
class EdotsAiPriorityScreen extends ConsumerStatefulWidget {
  const EdotsAiPriorityScreen({super.key});

  @override
  ConsumerState<EdotsAiPriorityScreen> createState() =>
      _EdotsAiPriorityScreenState();
}

class _EdotsAiPriorityScreenState extends ConsumerState<EdotsAiPriorityScreen> {
  String _tier = 'fast';

  /// Unsaved edits of the current tier; null while it matches the saved order.
  List<String>? _order;
  Set<String>? _off;
  bool _saving = false;

  void _pickTier(String tier) => setState(() {
    _tier = tier;
    _order = null;
    _off = null;
  });

  Future<void> _save(AiPriority saved) async {
    final order = _order ?? saved.orderFor(_tier);
    final off = _off ?? {...?saved.off[_tier]};
    setState(() => _saving = true);
    try {
      await ref
          .read(edotsClientProvider)
          .saveAiPriority(
            _tier,
            order,
            off: off,
            revision: saved.revisionFor(_tier),
          );
      ref.invalidate(edotsPriorityProvider);
      if (!mounted) return;
      setState(() {
        _order = null;
        _off = null;
      });
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(
          content: Text('Saved the ${aiTierLabels[_tier] ?? _tier} order.'),
        ),
      );
    } on EdotsException catch (error) {
      if (!mounted) return;
      if (error.stale) {
        ref.invalidate(edotsPriorityProvider);
        setState(() {
          _order = null;
          _off = null;
        });
      }
      showEdotsError(context, error);
    } catch (error) {
      if (mounted) showEdotsError(context, error);
    } finally {
      if (mounted) setState(() => _saving = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final priority = ref.watch(edotsPriorityProvider);
    final canManage = edotsCanManage(ref);
    final theme = Theme.of(context);
    return PageBody(
      maxWidth: 760,
      children: [
        const EdotsTabs(current: '/app/edots/ai'),
        const SampleBanner(),
        const PageHeading(
          'AI order',
          subtitle:
              'eDots tries these providers from the top. A provider without '
              'a key, or switched off, is skipped. Drag to reorder.',
        ),
        SingleChildScrollView(
          scrollDirection: Axis.horizontal,
          child: SegmentedButton<String>(
            segments: [
              for (final tier in aiTiers)
                ButtonSegment(value: tier, label: Text(aiTierLabels[tier]!)),
            ],
            selected: {_tier},
            onSelectionChanged: (value) => _pickTier(value.first),
          ),
        ),
        const SizedBox(height: 16),
        EdotsAsync<AiPriority>(
          value: priority,
          onRetry: () => ref.invalidate(edotsPriorityProvider),
          builder: (saved) {
            final order = _order ?? saved.orderFor(_tier);
            final off = _off ?? {...?saved.off[_tier]};
            final changed = _order != null || _off != null;
            return Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                ReorderableListView.builder(
                  shrinkWrap: true,
                  physics: const NeverScrollableScrollPhysics(),
                  buildDefaultDragHandles: false,
                  itemCount: order.length,
                  onReorderItem: canManage
                      ? (from, to) => setState(() {
                          final next = [...order];
                          final item = next.removeAt(from);
                          next.insert(to, item);
                          _order = next;
                          _off ??= {...off};
                        })
                      : (_, _) {},
                  itemBuilder: (context, index) {
                    final id = order[index];
                    final provider =
                        saved.provider(id) ?? AiProvider(id: id, name: id);
                    final on = !off.contains(id);
                    return _ProviderTile(
                      key: ValueKey('$_tier-$id'),
                      index: index,
                      provider: provider,
                      on: on,
                      enabled: canManage,
                      onChanged: (value) => setState(() {
                        final next = {...off};
                        if (value) {
                          next.remove(id);
                        } else {
                          next.add(id);
                        }
                        _off = next;
                        _order ??= [...order];
                      }),
                    );
                  },
                ),
                const SizedBox(height: 16),
                if (!canManage)
                  Text(
                    'Only a role that can change the agent\'s model settings '
                    'can reorder providers.',
                    style: theme.textTheme.bodySmall,
                  )
                else
                  Row(
                    mainAxisAlignment: MainAxisAlignment.end,
                    children: [
                      if (changed)
                        TextButton(
                          onPressed: _saving
                              ? null
                              : () => setState(() {
                                  _order = null;
                                  _off = null;
                                }),
                          child: const Text('Undo changes'),
                        ),
                      const SizedBox(width: 8),
                      FilledButton.icon(
                        key: const Key('edots-ai-save'),
                        onPressed: changed && !_saving
                            ? () => _save(saved)
                            : null,
                        icon: const Icon(LucideIcons.save, size: 16),
                        label: const Text('Save order'),
                      ),
                    ],
                  ),
              ],
            );
          },
        ),
      ],
    );
  }
}

class _ProviderTile extends StatelessWidget {
  const _ProviderTile({
    super.key,
    required this.index,
    required this.provider,
    required this.on,
    required this.enabled,
    required this.onChanged,
  });
  final int index;
  final AiProvider provider;
  final bool on, enabled;
  final ValueChanged<bool> onChanged;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final resting =
        provider.restingUntil != null &&
        provider.restingUntil!.isAfter(DateTime.now().toUtc());
    final notes = [
      provider.free ? 'Free tier' : 'Paid',
      if (!provider.hasKey) 'no key yet, skipped',
      if (resting) 'resting after errors',
    ];
    return Card(
      elevation: 0,
      margin: const EdgeInsets.symmetric(vertical: 4),
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(14),
        side: BorderSide(color: theme.colorScheme.outlineVariant),
      ),
      child: ListTile(
        leading: CircleAvatar(
          radius: 14,
          child: Text('${index + 1}', style: const TextStyle(fontSize: 12)),
        ),
        title: Text(
          provider.name,
          style: TextStyle(
            color: on && provider.hasKey
                ? null
                : theme.colorScheme.onSurfaceVariant,
          ),
        ),
        subtitle: Text(notes.join(' · '), style: theme.textTheme.bodySmall),
        trailing: Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            Switch(value: on, onChanged: enabled ? onChanged : null),
            if (enabled)
              ReorderableDragStartListener(
                index: index,
                child: const Padding(
                  padding: EdgeInsets.all(8),
                  child: Icon(LucideIcons.gripVertical, size: 18),
                ),
              ),
          ],
        ),
      ),
    );
  }
}
