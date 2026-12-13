package com.daqem.mctest.client;

import com.google.gson.JsonArray;
import com.google.gson.JsonObject;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.components.AbstractWidget;
import net.minecraft.client.gui.components.events.ContainerEventHandler;
import net.minecraft.client.gui.components.events.GuiEventListener;
import net.minecraft.client.gui.screens.Screen;

import java.util.ArrayList;
import java.util.List;

/**
 * Generic Screen + AbstractWidget tree walker for UI assertions and label-based widget clicking.
 */
public final class ScreenInspector {
    private ScreenInspector() {}

    public static JsonObject inspect(Minecraft mc) {
        Screen screen = mc.gui.screen();
        JsonObject res = new JsonObject();
        if (screen == null) {
            res.addProperty("open", false);
            res.add("widgets", new JsonArray());
            return res;
        }
        res.addProperty("open", true);
        res.addProperty("class_name", screen.getClass().getName());
        res.addProperty("title", screen.getTitle() != null ? screen.getTitle().getString() : "");
        res.addProperty("width", screen.width);
        res.addProperty("height", screen.height);

        List<AbstractWidget> widgets = collectWidgets(screen);
        JsonArray arr = new JsonArray();
        for (AbstractWidget w : widgets) {
            JsonObject obj = new JsonObject();
            obj.addProperty("class_name", w.getClass().getName());
            obj.addProperty("message", w.getMessage() != null ? w.getMessage().getString() : "");
            obj.addProperty("x", w.getX());
            obj.addProperty("y", w.getY());
            obj.addProperty("w", w.getWidth());
            obj.addProperty("h", w.getHeight());
            obj.addProperty("active", w.active);
            obj.addProperty("visible", w.isVisible());
            obj.addProperty("focused", w.isFocused());
            arr.add(obj);
        }
        res.add("widgets", arr);
        return res;
    }

    public static List<AbstractWidget> collectWidgets(ContainerEventHandler root) {
        List<AbstractWidget> out = new ArrayList<>();
        collectRecursive(root, out, 0);
        return out;
    }

    private static void collectRecursive(ContainerEventHandler container, List<AbstractWidget> out, int depth) {
        if (depth > 16 || container == null) {
            return;
        }
        for (GuiEventListener child : container.children()) {
            if (child instanceof AbstractWidget widget) {
                out.add(widget);
            }
            if (child instanceof ContainerEventHandler nested) {
                collectRecursive(nested, out, depth + 1);
            }
        }
    }

    public static AbstractWidget findWidget(Screen screen, String text, Integer index, String className) {
        List<AbstractWidget> widgets = collectWidgets(screen);
        List<AbstractWidget> filtered = new ArrayList<>();
        for (AbstractWidget w : widgets) {
            if (!w.isVisible()) {
                continue;
            }
            if (text != null && !text.isEmpty()) {
                String msg = w.getMessage() != null ? w.getMessage().getString() : "";
                if (!msg.contains(text)) {
                    continue;
                }
            }
            if (className != null && !className.isEmpty()) {
                String cls = w.getClass().getName();
                if (!cls.equals(className) && !cls.endsWith("." + className)) {
                    continue;
                }
            }
            filtered.add(w);
        }
        if (filtered.isEmpty()) {
            return null;
        }
        int idx = index != null ? index : 0;
        if (idx < 0 || idx >= filtered.size()) {
            return null;
        }
        return filtered.get(idx);
    }
}
